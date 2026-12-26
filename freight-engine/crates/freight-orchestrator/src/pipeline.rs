use carrier_gateway::dispatch::{
    compute_bol_sha256_hex, finalize_dispatched_shipment, format_driver_fairness_notes,
    DispatchPort, DispatchRequest,
};
use carrier_gateway::quote::{
    ensure_quote_fresh, filter_safe_offers, lock_quote, QuoteLane, QuotePort, QuoteRequest,
};
use freight_domain::cargo::{CartLine, EquipmentKind, RuleProfile};
use freight_domain::checkout::{
    AuthorizedOrder, CapturedShipment, DispatchedShipment, DriverFairnessNotes, LockedQuote,
    VoidedOrder,
};
use freight_domain::ids::{OrderId, QuoteId};
use freight_domain::site::{AccessorialFlags, SiteVerdict};
use freight_physics::planner::{plan_shipments, ShipmentPlan};
use partner_index::lookup::{
    rank_partners, required_capabilities_for, PartnerQueryPort, PartnerResolution,
    PartnerSearchQuery,
};
use serde::{Deserialize, Serialize};
use site_eval::port::{DestinationAddress, GeoHazardPort};
use site_eval::qualifier::{evaluate_site, QualificationRequest, SiteOverrideInput};

use crate::error::OrchestratorError;
use crate::ports::{LockedQuoteSnapshot, PaymentAuthRequest, PaymentClientPort, QuoteStorePort};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteFlowRequest {
    pub origin_postal_code: String,
    pub origin_country_code: String,
    pub destination: DestinationAddress,
    pub cart: Vec<CartLine>,
    pub liftgate_requested: bool,
    pub appointment_required: bool,
    pub needs_unload_assist: bool,
    pub site_override: SiteOverrideInput,
    pub gate_override: Option<freight_domain::site::GateOverride>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedShipmentOption {
    pub plan: ShipmentPlan,
    pub locked_quote: LockedQuote,
    pub unload_assist: Option<PartnerResolution>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuoteOutcome {
    SiteActionRequired {
        verdict: SiteVerdict,
        plans: Vec<ShipmentPlan>,
    },
    FallbackOptions {
        verdict: SiteVerdict,
        plans: Vec<ShipmentPlan>,
        shuttle_partners: PartnerResolution,
    },
    Quoted {
        verdict: SiteVerdict,
        shipments: Vec<QuotedShipmentOption>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutRequest {
    pub quote_id: QuoteId,
    pub payment_token: String,
    pub driver_notes: DriverFairnessNotes,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckoutOutcome {
    Captured(CapturedShipment),
    /// Carrier booking succeeded with a PRO #, but capture hit a transient failure;
    /// reconciler outbox retries capture idempotently instead of voiding a live truck.
    DispatchedCapturePending {
        shipment: DispatchedShipment,
        capture_error: String,
    },
    VoidedAfterDispatchFailure {
        voided: VoidedOrder,
        dispatch_error: String,
    },
}

pub async fn qualify_destination<G: GeoHazardPort>(
    geo: &G,
    address: &DestinationAddress,
    qual_req: &QualificationRequest,
) -> Result<SiteVerdict, OrchestratorError> {
    let signals = geo
        .lookup_signals(address, qual_req.required_trailer_ft)
        .await?;
    Ok(evaluate_site(qual_req, &signals))
}

pub async fn generate_locked_quotes<G, Q, P, S>(
    geo: &G,
    quotes_port: &Q,
    partners_port: &P,
    quote_store: &S,
    req: &QuoteFlowRequest,
    rules: &RuleProfile,
    now_unix_secs: u64,
) -> Result<QuoteOutcome, OrchestratorError>
where
    G: GeoHazardPort,
    Q: QuotePort,
    P: PartnerQueryPort,
    S: QuoteStorePort,
{
    let plans = plan_shipments(&req.cart, rules)?;

    let max_trailer_ft = plans
        .iter()
        .map(|p| match p.requirements.equipment {
            EquipmentKind::StraightBoxTruck26 => 26,
            EquipmentKind::HeavyFlatbedOrLowboy
            | EquipmentKind::AirRideConestogaOrFlatbed
            | EquipmentKind::AirRideDryVan => 53,
        })
        .max()
        .unwrap_or(53);

    let all_ltl_eligible = plans.iter().all(|p| p.ltl_eligible);
    let qual_req = QualificationRequest {
        required_trailer_ft: max_trailer_ft,
        ltl_eligible: all_ltl_eligible,
        liftgate_requested: req.liftgate_requested,
        appointment_required: req.appointment_required,
        site_override: req.site_override.clone(),
        gate_override: req.gate_override.clone(),
    };

    let verdict = qualify_destination(geo, &req.destination, &qual_req).await?;

    let approved_accessorials = match &verdict {
        SiteVerdict::Approved { accessorials, .. } => *accessorials,
        SiteVerdict::NeedsConstructionOverride { .. }
        | SiteVerdict::NeedsGateOverride { .. }
        | SiteVerdict::ManualVerificationRequired { .. } => {
            return Ok(QuoteOutcome::SiteActionRequired { verdict, plans });
        }
        SiteVerdict::FallbackOnly { .. } => {
            let max_gross = plans.iter().map(|p| p.total_gross_lbs).max().unwrap_or(0);
            let shuttle_query = PartnerSearchQuery {
                postal_code: req.destination.postal_code.clone(),
                country_code: req.destination.country_code.clone(),
                max_radius_miles: 50,
                required_capabilities: vec![
                    partner_index::lookup::UnloadCapability::StagingTransfer,
                ],
                min_weight_capacity_lbs: max_gross,
            };
            let shuttle_partners = match partners_port.find_partners(&shuttle_query).await {
                Ok(candidates) => rank_partners(candidates, &shuttle_query),
                Err(_) => PartnerResolution::ConciergeOrTerminalFallback {
                    reason: String::from(
                        "partner lookup unavailable; select arterial staging or hold at terminal",
                    ),
                },
            };
            return Ok(QuoteOutcome::FallbackOptions {
                verdict,
                plans,
                shuttle_partners,
            });
        }
    };

    let mut quoted_shipments = Vec::with_capacity(plans.len());
    for plan in plans {
        let quote_req = QuoteRequest {
            lane: QuoteLane {
                origin_postal_code: req.origin_postal_code.clone(),
                origin_country_code: req.origin_country_code.clone(),
                destination_postal_code: req.destination.postal_code.clone(),
                destination_country_code: req.destination.country_code.clone(),
            },
            total_gross_lbs: plan.total_gross_lbs,
            max_piece: plan.max_piece,
            requirements: plan.requirements,
            ltl_eligible: plan.ltl_eligible,
            overweight_permit_required: plan.overweight_permit_required,
            accessorials: approved_accessorials,
        };

        let offers = quotes_port.fetch_quotes(&quote_req).await?;
        let mut safe_offers = filter_safe_offers(offers, &plan.requirements)?;
        safe_offers.sort_by_key(|o| o.total_cents);

        let chosen = safe_offers.swap_remove(0);
        let locked = lock_quote(
            chosen,
            plan.total_gross_lbs,
            approved_accessorials,
            now_unix_secs,
            rules.quote_ttl_secs,
        );

        let snapshot = LockedQuoteSnapshot {
            quote: locked.clone(),
            origin_postal_code: req.origin_postal_code.clone(),
            origin_country_code: req.origin_country_code.clone(),
            destination_postal_code: req.destination.postal_code.clone(),
            destination_country_code: req.destination.country_code.clone(),
            requirements: plan.requirements,
            accessorials: approved_accessorials,
        };
        quote_store.save_snapshot(&snapshot).await?;

        let unload_assist = if req.needs_unload_assist {
            let query = PartnerSearchQuery {
                postal_code: req.destination.postal_code.clone(),
                country_code: req.destination.country_code.clone(),
                max_radius_miles: 50,
                required_capabilities: required_capabilities_for(&plan.requirements, false),
                min_weight_capacity_lbs: plan.total_gross_lbs,
            };
            let resolution = match partners_port.find_partners(&query).await {
                Ok(candidates) => rank_partners(candidates, &query),
                Err(_) => PartnerResolution::ConciergeOrTerminalFallback {
                    reason: String::from("partner lookup temporarily degraded"),
                },
            };
            Some(resolution)
        } else {
            None
        };

        quoted_shipments.push(QuotedShipmentOption {
            plan,
            locked_quote: locked,
            unload_assist,
        });
    }

    Ok(QuoteOutcome::Quoted {
        verdict,
        shipments: quoted_shipments,
    })
}

pub async fn execute_checkout<S, P, D>(
    quote_store: &S,
    payment_client: &P,
    dispatch_port: &D,
    req: &CheckoutRequest,
    now_unix_secs: u64,
) -> Result<CheckoutOutcome, OrchestratorError>
where
    S: QuoteStorePort,
    P: PaymentClientPort,
    D: DispatchPort,
{
    let snapshot = quote_store.load_snapshot(req.quote_id).await?;
    ensure_quote_fresh(&snapshot.quote, now_unix_secs)?;

    let order_id = OrderId::new_v4();
    let auth_req = PaymentAuthRequest {
        order_id,
        quote_id: snapshot.quote.quote_id,
        amount_cents: snapshot.quote.total_cents,
        payment_token: req.payment_token.clone(),
        idempotency_key: format!("auth:{}", req.idempotency_key),
    };

    let auth_res = payment_client.authorize_hold(&auth_req).await?;
    let authorized = AuthorizedOrder {
        quote_id: snapshot.quote.quote_id,
        order_id,
        payment_id: auth_res.payment_id,
        authorized_cents: auth_res.authorized_cents,
    };

    let formatted_notes = format_driver_fairness_notes(
        &req.driver_notes,
        &snapshot.requirements,
        &AccessorialFlags {
            residential_delivery: snapshot.accessorials.residential_delivery,
            liftgate_requested: snapshot.accessorials.liftgate_requested,
            limited_access_jobsite: snapshot.accessorials.limited_access_jobsite,
            delivery_appointment_required: snapshot.accessorials.delivery_appointment_required,
        },
    );

    let bol_sha256_hex = compute_bol_sha256_hex(
        snapshot.quote.quote_id,
        order_id,
        &snapshot.quote.carrier_code,
        &snapshot.origin_postal_code,
        &snapshot.destination_postal_code,
        snapshot.quote.total_gross_lbs,
        &formatted_notes,
    );

    let dispatch_req = DispatchRequest {
        quote_id: snapshot.quote.quote_id,
        order_id,
        carrier_code: snapshot.quote.carrier_code,
        origin_postal_code: snapshot.origin_postal_code,
        destination_postal_code: snapshot.destination_postal_code,
        total_gross_lbs: snapshot.quote.total_gross_lbs,
        requirements: snapshot.requirements,
        accessorials: snapshot.accessorials,
        formatted_driver_notes: formatted_notes,
        bol_sha256_hex: bol_sha256_hex.clone(),
    };

    match dispatch_port.book_shipment(&dispatch_req).await {
        Ok(confirmation) => {
            let dispatched = finalize_dispatched_shipment(authorized, confirmation, bol_sha256_hex);

            let capture_key = format!("cap:{}", req.idempotency_key);
            match payment_client
                .capture(dispatched.payment_id, dispatched.order_id, &capture_key)
                .await
            {
                Ok(()) => Ok(CheckoutOutcome::Captured(CapturedShipment {
                    order_id: dispatched.order_id,
                    payment_id: dispatched.payment_id,
                    shipment_id: dispatched.shipment_id,
                    captured_cents: snapshot.quote.total_cents,
                    pro_number: dispatched.pro_number,
                })),
                Err(err) => Ok(CheckoutOutcome::DispatchedCapturePending {
                    shipment: dispatched,
                    capture_error: err.to_string(),
                }),
            }
        }
        Err(dispatch_err) => {
            let reason = dispatch_err.to_string();
            let void_key = format!("void:{}", req.idempotency_key);
            let _ = payment_client
                .void(
                    authorized.payment_id,
                    authorized.order_id,
                    &reason,
                    &void_key,
                )
                .await;

            Ok(CheckoutOutcome::VoidedAfterDispatchFailure {
                voided: VoidedOrder {
                    order_id: authorized.order_id,
                    payment_id: authorized.payment_id,
                    reason: reason.clone(),
                },
                dispatch_error: reason,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use carrier_gateway::dispatch::{DispatchConfirmation, DispatchPort, DispatchRequest};
    use carrier_gateway::error::CarrierError;
    use carrier_gateway::quote::{QuoteOffer, QuotePort, QuoteRequest};
    use freight_domain::cargo::{
        CargoForm, CartLine, DimensionsInches, EquipmentKind, FreightRequirements, PackagingKind,
        RuleProfile,
    };
    use freight_domain::checkout::{DriverFairnessNotes, LockedQuote};
    use freight_domain::ids::{OrderId, PaymentId, QuoteId, ShipmentId};
    use freight_domain::site::{AccessorialFlags, GroundSurface, RoadHazard};
    use partner_index::error::PartnerError;
    use partner_index::lookup::{PartnerCandidate, PartnerQueryPort, PartnerSearchQuery};
    use site_eval::error::SiteError;
    use site_eval::port::{DestinationAddress, GeoHazardPort, RawGeoSignals, RdiKind};
    use site_eval::qualifier::SiteOverrideInput;
    use std::collections::HashMap;
    
    use std::sync::{Arc, Mutex};

    use super::{
        execute_checkout, generate_locked_quotes, CheckoutOutcome, CheckoutRequest,
        QuoteFlowRequest, QuoteOutcome,
    };
    use crate::error::{OrchestratorError, PaymentClientError, QuoteStoreError};
    use crate::ports::{
        LockedQuoteSnapshot, PaymentAuthRequest, PaymentAuthResult, PaymentClientPort,
        QuoteStorePort,
    };
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct FakeDeps {
        reject_dispatch: AtomicBool,
        capture_calls: AtomicUsize,
        void_calls: AtomicUsize,
        audit_calls: AtomicUsize,
    }

    impl FakeDeps {
        fn new() -> Self {
            Self {
                reject_dispatch: AtomicBool::new(false),
                capture_calls: AtomicUsize::new(0),
                void_calls: AtomicUsize::new(0),
                audit_calls: AtomicUsize::new(0),
            }
        }

        fn with_rejected_dispatch() -> Self {
            Self {
                reject_dispatch: AtomicBool::new(true),
                capture_calls: AtomicUsize::new(0),
                void_calls: AtomicUsize::new(0),
                audit_calls: AtomicUsize::new(0),
            }
        }
    }
    struct MockGeo {
        signals: RawGeoSignals,
    }

    impl GeoHazardPort for MockGeo {
        async fn lookup_signals(
            &self,
            _address: &DestinationAddress,
            _trailer_ft: u8,
        ) -> Result<RawGeoSignals, SiteError> {
            Ok(self.signals.clone())
        }
    }

    struct MockQuotes;

    impl QuotePort for MockQuotes {
        async fn fetch_quotes(&self, _req: &QuoteRequest) -> Result<Vec<QuoteOffer>, CarrierError> {
            Ok(vec![
                QuoteOffer {
                    carrier_code: String::from("BAD_LTL"),
                    service_level: String::from("Standard LTL"),
                    total_cents: 120_000,
                    transit_days: 5,
                    uses_ltl_cross_dock: true,
                },
                QuoteOffer {
                    carrier_code: String::from("AIR_CONESTOGA"),
                    service_level: String::from("Dedicated Air-Ride"),
                    total_cents: 340_000,
                    transit_days: 3,
                    uses_ltl_cross_dock: false,
                },
            ])
        }
    }

    struct MockPartners;

    impl PartnerQueryPort for MockPartners {
        async fn find_partners(
            &self,
            _query: &PartnerSearchQuery,
        ) -> Result<Vec<PartnerCandidate>, PartnerError> {
            Ok(Vec::new())
        }
    }

    struct MemoryQuoteStore {
        rows: Mutex<HashMap<QuoteId, LockedQuoteSnapshot>>,
    }

    impl MemoryQuoteStore {
        fn new() -> Self {
            Self {
                rows: Mutex::new(HashMap::new()),
            }
        }
    }

    impl QuoteStorePort for MemoryQuoteStore {
        async fn save_snapshot(
            &self,
            snapshot: &LockedQuoteSnapshot,
        ) -> Result<(), QuoteStoreError> {
            let mut guard = match self.rows.lock() {
                Ok(g) => g,
                Err(_) => {
                    return Err(QuoteStoreError::Backend {
                        detail: String::from("mutex poisoned"),
                    })
                }
            };
            guard.insert(snapshot.quote.quote_id, snapshot.clone());
            Ok(())
        }

        async fn load_snapshot(
            &self,
            quote_id: QuoteId,
        ) -> Result<LockedQuoteSnapshot, QuoteStoreError> {
            let guard = match self.rows.lock() {
                Ok(g) => g,
                Err(_) => {
                    return Err(QuoteStoreError::Backend {
                        detail: String::from("mutex poisoned"),
                    })
                }
            };
            guard
                .get(&quote_id)
                .cloned()
                .ok_or(QuoteStoreError::NotFound { quote_id })
        }
    }

    struct MockPayments {
        captured: Arc<Mutex<bool>>,
        voided: Arc<Mutex<bool>>,
    }

    impl PaymentClientPort for MockPayments {
        async fn authorize_hold(
            &self,
            req: &PaymentAuthRequest,
        ) -> Result<PaymentAuthResult, PaymentClientError> {
            Ok(PaymentAuthResult {
                payment_id: PaymentId::new_v4(),
                authorized_cents: req.amount_cents,
            })
        }

        async fn capture(
            &self,
            _payment_id: PaymentId,
            _order_id: OrderId,
            _key: &str,
        ) -> Result<(), PaymentClientError> {
            if let Ok(mut flag) = self.captured.lock() {
                *flag = true;
            }
            Ok(())
        }

        async fn void(
            &self,
            _payment_id: PaymentId,
            _order_id: OrderId,
            _reason: &str,
            _key: &str,
        ) -> Result<(), PaymentClientError> {
            if let Ok(mut flag) = self.voided.lock() {
                *flag = true;
            }
            Ok(())
        }
    }

    struct MockDispatch {
        should_fail: bool,
    }

    impl DispatchPort for MockDispatch {
        async fn book_shipment(
            &self,
            _req: &DispatchRequest,
        ) -> Result<DispatchConfirmation, CarrierError> {
            if self.should_fail {
                return Err(CarrierError::DispatchRejected {
                    provider: "Freightview",
                    reason: String::from("no truck capacity on lane"),
                });
            }
            Ok(DispatchConfirmation {
                shipment_id: ShipmentId::new_v4(),
                pro_number: String::from("PRO-884120"),
                pickup_window: String::from("2025-05-01 09:00-12:00"),
            })
        }
    }

    #[tokio::test]
    async fn quote_filters_unsafe_cross_dock_and_checkout_captures_on_pro() {
        let geo = MockGeo {
            signals: RawGeoSignals {
                rdi: RdiKind::Commercial,
                parcel_is_hoa_or_private_road: false,
                parcel_is_under_construction: false,
                hazards: Vec::new(),
                source_degraded: false,
                fetched_at_unix_secs: 1_000,
            },
        };
        let store = MemoryQuoteStore::new();
        let req = QuoteFlowRequest {
            origin_postal_code: String::from("07102"),
            origin_country_code: String::from("US"),
            destination: DestinationAddress {
                street: String::from("500 Industrial Pkwy"),
                city: String::from("Troy"),
                state: String::from("MI"),
                postal_code: String::from("48084"),
                country_code: String::from("US"),
            },
            cart: vec![CartLine {
                line_id: 1,
                form: CargoForm::FullSlab,
                packaging: PackagingKind::SteelAFrame,
                quantity: 5,
                net_weight_lbs: 5_000,
                tare_weight_lbs: 0,
                max_piece: DimensionsInches {
                    length_in: 120,
                    width_or_thickness_in: 2,
                    height_in: 70,
                },
            }],
            liftgate_requested: false,
            appointment_required: true,
            needs_unload_assist: false,
            site_override: SiteOverrideInput::NoneProvided,
            gate_override: None,
        };

        let outcome = match generate_locked_quotes(
            &geo,
            &MockQuotes,
            &MockPartners,
            &store,
            &req,
            &RuleProfile::default(),
            1_000,
        )
        .await
        {
            Ok(o) => o,
            Err(err) => panic!("quote generation failed: {err}"),
        };

        let quote_id = match outcome {
            QuoteOutcome::Quoted { shipments, .. } => {
                assert_eq!(shipments.len(), 1);
                assert_eq!(shipments[0].locked_quote.carrier_code, "AIR_CONESTOGA");
                shipments[0].locked_quote.quote_id
            }
            other => panic!("expected Quoted outcome, got {other:?}"),
        };

        let captured = Arc::new(Mutex::new(false));
        let voided = Arc::new(Mutex::new(false));
        let payments = MockPayments {
            captured: Arc::clone(&captured),
            voided: Arc::clone(&voided),
        };

        let checkout_res = match execute_checkout(
            &store,
            &payments,
            &MockDispatch { should_fail: false },
            &CheckoutRequest {
                quote_id,
                payment_token: String::from("tok_test"),
                driver_notes: DriverFairnessNotes {
                    turnaround_notes: String::from("Commercial bay 3"),
                    ground_surface: Some(GroundSurface::Paved),
                    unloading_equipment: String::from("Overhead slab crane"),
                    site_or_gate_contact: String::from("248-555-0100"),
                    delivery_window: String::from("08:00-12:00"),
                },
                idempotency_key: String::from("ord-1"),
            },
            1_100,
        )
        .await
        {
            Ok(res) => res,
            Err(err) => panic!("checkout failed: {err}"),
        };

        assert!(matches!(checkout_res, CheckoutOutcome::Captured(_)));
        assert!(captured.lock().is_ok_and(|g| *g));
        assert!(!voided.lock().is_ok_and(|g| *g));
    }

    #[tokio::test]
    async fn dispatch_failure_triggers_compensating_payment_void() {
        let store = MemoryQuoteStore::new();
        let quote_id = QuoteId::new_v4();
        let snap = LockedQuoteSnapshot {
            quote: LockedQuote {
                quote_id,
                total_cents: 250_000,
                total_gross_lbs: 6_600,
                expires_at_unix_secs: 2_000,
                carrier_code: String::from("AIR_CONESTOGA"),
                accessorials: AccessorialFlags::default(),
            },
            origin_postal_code: String::from("07102"),
            origin_country_code: String::from("US"),
            destination_postal_code: String::from("48084"),
            destination_country_code: String::from("US"),
            requirements: FreightRequirements {
                air_ride: true,
                a_frame_required: true,
                no_cross_dock: true,
                tarp_or_enclosed: true,
                equipment: EquipmentKind::AirRideConestogaOrFlatbed,
            },
            accessorials: AccessorialFlags::default(),
        };
        if let Err(err) = store.save_snapshot(&snap).await {
            panic!("failed saving snapshot: {err}");
        }

        let captured = Arc::new(Mutex::new(false));
        let voided = Arc::new(Mutex::new(false));
        let payments = MockPayments {
            captured: Arc::clone(&captured),
            voided: Arc::clone(&voided),
        };

        let checkout_res = match execute_checkout(
            &store,
            &payments,
            &MockDispatch { should_fail: true },
            &CheckoutRequest {
                quote_id,
                payment_token: String::from("tok_test"),
                driver_notes: DriverFairnessNotes {
                    turnaround_notes: String::from("Pad"),
                    ground_surface: Some(GroundSurface::CompactedGravel),
                    unloading_equipment: String::from("Boom forklift"),
                    site_or_gate_contact: String::from("561-555-0111"),
                    delivery_window: String::from("09:00-11:00"),
                },
                idempotency_key: String::from("ord-2"),
            },
            1_500,
        )
        .await
        {
            Ok(res) => res,
            Err(err) => panic!("expected VoidedAfterDispatchFailure, got {err}"),
        };

        assert!(matches!(
            checkout_res,
            CheckoutOutcome::VoidedAfterDispatchFailure { .. }
        ));
        assert!(!captured.lock().is_ok_and(|g| *g));
        assert!(voided.lock().is_ok_and(|g| *g));
    }

    #[tokio::test]
    async fn expired_quote_blocks_checkout_before_payment_authorization() {
        let store = MemoryQuoteStore::new();
        let quote_id = QuoteId::new_v4();
        let snap = LockedQuoteSnapshot {
            quote: LockedQuote {
                quote_id,
                total_cents: 150_000,
                total_gross_lbs: 3_000,
                expires_at_unix_secs: 1_000,
                carrier_code: String::from("AIR_CONESTOGA"),
                accessorials: AccessorialFlags::default(),
            },
            origin_postal_code: String::from("07102"),
            origin_country_code: String::from("US"),
            destination_postal_code: String::from("48084"),
            destination_country_code: String::from("US"),
            requirements: FreightRequirements {
                air_ride: true,
                a_frame_required: true,
                no_cross_dock: true,
                tarp_or_enclosed: true,
                equipment: EquipmentKind::AirRideConestogaOrFlatbed,
            },
            accessorials: AccessorialFlags::default(),
        };
        if let Err(err) = store.save_snapshot(&snap).await {
            panic!("failed saving snapshot: {err}");
        }

        let payments = MockPayments {
            captured: Arc::new(Mutex::new(false)),
            voided: Arc::new(Mutex::new(false)),
        };

        let res = execute_checkout(
            &store,
            &payments,
            &MockDispatch { should_fail: false },
            &CheckoutRequest {
                quote_id,
                payment_token: String::from("tok_test"),
                driver_notes: DriverFairnessNotes {
                    turnaround_notes: String::from("Bay 1"),
                    ground_surface: Some(GroundSurface::Paved),
                    unloading_equipment: String::from("Crane"),
                    site_or_gate_contact: String::from("248-555-0100"),
                    delivery_window: String::from("08:00-10:00"),
                },
                idempotency_key: String::from("ord-3"),
            },
            1_001,
        )
        .await;

        assert!(matches!(
            res,
            Err(OrchestratorError::Carrier(
                CarrierError::QuoteExpired { .. }
            ))
        ));
    }

    #[tokio::test]
    async fn gated_site_stops_before_calling_carrier_quotes() {
        let geo = MockGeo {
            signals: RawGeoSignals {
                rdi: RdiKind::Residential,
                parcel_is_hoa_or_private_road: true,
                parcel_is_under_construction: false,
                hazards: vec![RoadHazard::PrivateOrGatedRoad],
                source_degraded: false,
                fetched_at_unix_secs: 1_000,
            },
        };
        let store = MemoryQuoteStore::new();
        let req = QuoteFlowRequest {
            origin_postal_code: String::from("33101"),
            origin_country_code: String::from("US"),
            destination: DestinationAddress {
                street: String::from("100 Royal Palm Way"),
                city: String::from("Boca Raton"),
                state: String::from("FL"),
                postal_code: String::from("33432"),
                country_code: String::from("US"),
            },
            cart: vec![CartLine {
                line_id: 1,
                form: CargoForm::FullSlab,
                packaging: PackagingKind::SteelAFrame,
                quantity: 3,
                net_weight_lbs: 3_000,
                tare_weight_lbs: 0,
                max_piece: DimensionsInches {
                    length_in: 115,
                    width_or_thickness_in: 2,
                    height_in: 68,
                },
            }],
            liftgate_requested: false,
            appointment_required: true,
            needs_unload_assist: false,
            site_override: SiteOverrideInput::NoneProvided,
            gate_override: None,
        };

        let res = match generate_locked_quotes(
            &geo,
            &MockQuotes,
            &MockPartners,
            &store,
            &req,
            &RuleProfile::default(),
            1_000,
        )
        .await
        {
            Ok(o) => o,
            Err(err) => panic!("expected early site action prompt, got {err}"),
        };

        assert!(matches!(res, QuoteOutcome::SiteActionRequired { .. }));
    }
}
