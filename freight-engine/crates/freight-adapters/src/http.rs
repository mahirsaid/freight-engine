use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;
use carrier_gateway::dispatch::{DispatchConfirmation, DispatchPort, DispatchRequest};
use carrier_gateway::error::CarrierError;
use carrier_gateway::quote::{QuoteOffer, QuotePort, QuoteRequest};
use freight_api::security::RedactedSecret;
use freight_domain::ids::{OrderId, PaymentId, ShipmentId};
use freight_domain::site::RoadHazard;
use freight_orchestrator::error::PaymentClientError;
use freight_orchestrator::ports::{PaymentAuthRequest, PaymentAuthResult, PaymentClientPort};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use site_eval::error::SiteError;
use site_eval::port::{DestinationAddress, GeoHazardPort, RawGeoSignals, RdiKind};

#[derive(Clone)]
pub struct ProviderEndpoint {
    pub base_url: String,
    pub secret: Option<RedactedSecret>,
}

#[derive(Clone)]
pub struct GeoEndpoints {
    pub rdi_endpoint: String,
    pub truck_routing_endpoint: String,
    pub api_key: Option<RedactedSecret>,
}

#[derive(Clone)]
pub struct FreightviewAdapter {
    pub client: Client,
    pub endpoint: Arc<ArcSwap<ProviderEndpoint>>,
}

impl FreightviewAdapter {
    pub fn new(client: Client, base_url: String, api_key: RedactedSecret) -> Self {
        Self {
            client,
            endpoint: Arc::new(ArcSwap::from_pointee(ProviderEndpoint {
                base_url: base_url.trim_end_matches('/').to_string(),
                secret: Some(api_key),
            })),
        }
    }

    pub fn from_shared(client: Client, endpoint: Arc<ArcSwap<ProviderEndpoint>>) -> Self {
        Self { client, endpoint }
    }

    pub fn endpoint_handle(&self) -> Arc<ArcSwap<ProviderEndpoint>> {
        Arc::clone(&self.endpoint)
    }
}

#[derive(Serialize)]
struct FreightviewRateRequest<'a> {
    origin_postal_code: &'a str,
    origin_country_code: &'a str,
    destination_postal_code: &'a str,
    destination_country_code: &'a str,
    total_gross_lbs: u32,
    length_in: u16,
    width_in: u16,
    height_in: u16,
    air_ride: bool,
    no_cross_dock: bool,
    residential_delivery: bool,
    liftgate_delivery: bool,
    limited_access: bool,
    appointment_delivery: bool,
    overweight_permit: bool,
}

#[derive(Deserialize)]
struct FreightviewRateResponse {
    offers: Vec<FreightviewOfferDto>,
}

#[derive(Deserialize)]
struct FreightviewOfferDto {
    carrier_code: String,
    service_level: String,
    total_cents: i64,
    transit_days: u16,
    uses_ltl_cross_dock: bool,
}

#[derive(Serialize)]
struct FreightviewDispatchPayload<'a> {
    quote_id: String,
    order_id: String,
    carrier_code: &'a str,
    origin_postal_code: &'a str,
    destination_postal_code: &'a str,
    total_gross_lbs: u32,
    driver_notes: &'a str,
    bol_sha256_hex: &'a str,
}

#[derive(Deserialize)]
struct FreightviewDispatchResponse {
    pro_number: String,
    pickup_window: String,
}

impl QuotePort for FreightviewAdapter {
    async fn fetch_quotes(&self, req: &QuoteRequest) -> Result<Vec<QuoteOffer>, CarrierError> {
        let ep = self.endpoint.load();
        let url = format!("{}/api/v1.0/rates", ep.base_url.trim_end_matches('/'));
        let payload = FreightviewRateRequest {
            origin_postal_code: &req.lane.origin_postal_code,
            origin_country_code: &req.lane.origin_country_code,
            destination_postal_code: &req.lane.destination_postal_code,
            destination_country_code: &req.lane.destination_country_code,
            total_gross_lbs: req.total_gross_lbs,
            length_in: req.max_piece.length_in,
            width_in: req.max_piece.width_or_thickness_in,
            height_in: req.max_piece.height_in,
            air_ride: req.requirements.air_ride,
            no_cross_dock: req.requirements.no_cross_dock,
            residential_delivery: req.accessorials.residential_delivery,
            liftgate_delivery: req.accessorials.liftgate_requested,
            limited_access: req.accessorials.limited_access_jobsite,
            appointment_delivery: req.accessorials.delivery_appointment_required,
            overweight_permit: req.overweight_permit_required,
        };

        let mut builder = self.client.post(&url);
        if let Some(ref key) = ep.secret {
            builder = builder.bearer_auth(key.expose());
        }

        let resp = builder
            .json(&payload)
            .send()
            .await
            .map_err(|err| CarrierError::UpstreamUnavailable {
                provider: "Freightview",
                detail: err.to_string(),
            })?;

        if !resp.status().is_success() {
            return Err(CarrierError::UpstreamUnavailable {
                provider: "Freightview",
                detail: format!("HTTP {}", resp.status()),
            });
        }

        let parsed: FreightviewRateResponse =
            resp.json()
                .await
                .map_err(|err| CarrierError::UpstreamUnavailable {
                    provider: "Freightview",
                    detail: err.to_string(),
                })?;

        Ok(parsed
            .offers
            .into_iter()
            .map(|o| QuoteOffer {
                carrier_code: o.carrier_code,
                service_level: o.service_level,
                total_cents: o.total_cents,
                transit_days: o.transit_days,
                uses_ltl_cross_dock: o.uses_ltl_cross_dock,
            })
            .collect())
    }
}

impl DispatchPort for FreightviewAdapter {
    async fn book_shipment(
        &self,
        req: &DispatchRequest,
    ) -> Result<DispatchConfirmation, CarrierError> {
        let ep = self.endpoint.load();
        let url = format!("{}/api/v1.0/shipments", ep.base_url.trim_end_matches('/'));
        let payload = FreightviewDispatchPayload {
            quote_id: req.quote_id.to_string(),
            order_id: req.order_id.to_string(),
            carrier_code: &req.carrier_code,
            origin_postal_code: &req.origin_postal_code,
            destination_postal_code: &req.destination_postal_code,
            total_gross_lbs: req.total_gross_lbs,
            driver_notes: &req.formatted_driver_notes,
            bol_sha256_hex: &req.bol_sha256_hex,
        };

        let mut builder = self
            .client
            .post(&url)
            .header("Idempotency-Key", req.order_id.to_string());
        if let Some(ref key) = ep.secret {
            builder = builder.bearer_auth(key.expose());
        }

        let resp = builder
            .json(&payload)
            .send()
            .await
            .map_err(|err| CarrierError::UpstreamUnavailable {
                provider: "Freightview",
                detail: err.to_string(),
            })?;

        if resp.status() == StatusCode::UNPROCESSABLE_ENTITY {
            let reason = resp
                .text()
                .await
                .unwrap_or_else(|_| String::from("rejected"));
            return Err(CarrierError::DispatchRejected {
                provider: "Freightview",
                reason,
            });
        }

        if !resp.status().is_success() {
            return Err(CarrierError::UpstreamUnavailable {
                provider: "Freightview",
                detail: format!("HTTP {}", resp.status()),
            });
        }

        let parsed: FreightviewDispatchResponse =
            resp.json()
                .await
                .map_err(|err| CarrierError::UpstreamUnavailable {
                    provider: "Freightview",
                    detail: err.to_string(),
                })?;

        Ok(DispatchConfirmation {
            shipment_id: ShipmentId::new_v4(),
            pro_number: parsed.pro_number,
            pickup_window: parsed.pickup_window,
        })
    }
}

#[derive(Clone)]
pub struct HttpGeoHazardAdapter {
    pub client: Client,
    pub endpoints: Arc<ArcSwap<GeoEndpoints>>,
}

impl HttpGeoHazardAdapter {
    pub fn new(
        client: Client,
        rdi_endpoint: String,
        truck_routing_endpoint: String,
        api_key: RedactedSecret,
    ) -> Self {
        Self {
            client,
            endpoints: Arc::new(ArcSwap::from_pointee(GeoEndpoints {
                rdi_endpoint,
                truck_routing_endpoint,
                api_key: Some(api_key),
            })),
        }
    }

    pub fn from_shared(client: Client, endpoints: Arc<ArcSwap<GeoEndpoints>>) -> Self {
        Self { client, endpoints }
    }

    pub fn endpoints_handle(&self) -> Arc<ArcSwap<GeoEndpoints>> {
        Arc::clone(&self.endpoints)
    }
}

#[derive(Deserialize)]
struct GeoServiceResponse {
    rdi: RdiKind,
    parcel_is_hoa_or_private_road: bool,
    parcel_is_under_construction: bool,
    hazards: Vec<RoadHazard>,
}

impl GeoHazardPort for HttpGeoHazardAdapter {
    async fn lookup_signals(
        &self,
        address: &DestinationAddress,
        trailer_ft: u8,
    ) -> Result<RawGeoSignals, SiteError> {
        address.validate()?;
        let now = current_unix_secs();
        let ep = self.endpoints.load();

        let mut rdi_builder = self.client.post(&ep.rdi_endpoint);
        if let Some(ref key) = ep.api_key {
            rdi_builder = rdi_builder.bearer_auth(key.expose());
        }

        let rdi_resp = rdi_builder
            .json(address)
            .send()
            .await
            .map_err(|err| SiteError::UpstreamUnavailable {
                provider: "RDI",
                detail: err.to_string(),
            })?;

        if !rdi_resp.status().is_success() {
            return Err(SiteError::UpstreamUnavailable {
                provider: "RDI",
                detail: format!("HTTP {}", rdi_resp.status()),
            });
        }

        let primary: GeoServiceResponse =
            rdi_resp
                .json()
                .await
                .map_err(|err| SiteError::UpstreamUnavailable {
                    provider: "RDI",
                    detail: err.to_string(),
                })?;

        // Secondary commercial truck routing / OSM hazard enrichment degrades
        // gracefully rather than failing the whole site check.
        let mut hazards = primary.hazards;
        let mut degraded = false;

        let route_query = serde_json::json!({
            "address": address,
            "trailer_ft": trailer_ft,
        });

        let mut route_builder = self.client.post(&ep.truck_routing_endpoint);
        if let Some(ref key) = ep.api_key {
            route_builder = route_builder.bearer_auth(key.expose());
        }

        match route_builder.json(&route_query).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(extra) = resp.json::<Vec<RoadHazard>>().await {
                    for h in extra {
                        if !hazards.contains(&h) {
                            hazards.push(h);
                        }
                    }
                } else {
                    degraded = true;
                }
            }
            _ => degraded = true,
        }

        Ok(RawGeoSignals {
            rdi: primary.rdi,
            parcel_is_hoa_or_private_road: primary.parcel_is_hoa_or_private_road,
            parcel_is_under_construction: primary.parcel_is_under_construction,
            hazards,
            source_degraded: degraded,
            fetched_at_unix_secs: now,
        })
    }
}

#[derive(Clone)]
pub struct HttpPaymentClient {
    pub client: Client,
    pub endpoint: Arc<ArcSwap<ProviderEndpoint>>,
}

impl HttpPaymentClient {
    pub fn new(client: Client, base_url: String, service_token: RedactedSecret) -> Self {
        Self {
            client,
            endpoint: Arc::new(ArcSwap::from_pointee(ProviderEndpoint {
                base_url: base_url.trim_end_matches('/').to_string(),
                secret: Some(service_token),
            })),
        }
    }

    pub fn from_shared(client: Client, endpoint: Arc<ArcSwap<ProviderEndpoint>>) -> Self {
        Self { client, endpoint }
    }

    pub fn endpoint_handle(&self) -> Arc<ArcSwap<ProviderEndpoint>> {
        Arc::clone(&self.endpoint)
    }
}

#[derive(Deserialize)]
struct PaymentServiceAuthResponse {
    payment_id: PaymentId,
    authorized_cents: i64,
}

#[derive(Serialize)]
struct VoidBody<'a> {
    order_id: OrderId,
    reason: &'a str,
}

impl PaymentClientPort for HttpPaymentClient {
    async fn authorize_hold(
        &self,
        req: &PaymentAuthRequest,
    ) -> Result<PaymentAuthResult, PaymentClientError> {
        let ep = self.endpoint.load();
        let url = format!(
            "{}/v1/payments/authorize",
            ep.base_url.trim_end_matches('/')
        );

        let mut builder = self
            .client
            .post(&url)
            .header("Idempotency-Key", &req.idempotency_key);
        if let Some(ref token) = ep.secret {
            builder = builder.bearer_auth(token.expose());
        }

        let resp = builder
            .json(req)
            .send()
            .await
            .map_err(|err| PaymentClientError::Unavailable {
                detail: err.to_string(),
            })?;

        if resp.status() == StatusCode::PAYMENT_REQUIRED
            || resp.status() == StatusCode::UNPROCESSABLE_ENTITY
        {
            let reason = resp
                .text()
                .await
                .unwrap_or_else(|_| String::from("authorization declined"));
            return Err(PaymentClientError::Declined { reason });
        }

        if !resp.status().is_success() {
            return Err(PaymentClientError::Unavailable {
                detail: format!("HTTP {}", resp.status()),
            });
        }

        let parsed: PaymentServiceAuthResponse =
            resp.json()
                .await
                .map_err(|err| PaymentClientError::Unavailable {
                    detail: err.to_string(),
                })?;

        Ok(PaymentAuthResult {
            payment_id: parsed.payment_id,
            authorized_cents: parsed.authorized_cents,
        })
    }

    async fn capture(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        idempotency_key: &str,
    ) -> Result<(), PaymentClientError> {
        let ep = self.endpoint.load();
        let url = format!(
            "{}/v1/payments/{}/capture",
            ep.base_url.trim_end_matches('/'),
            payment_id
        );

        let mut builder = self
            .client
            .post(&url)
            .header("Idempotency-Key", idempotency_key);
        if let Some(ref token) = ep.secret {
            builder = builder.bearer_auth(token.expose());
        }

        let resp = builder
            .json(&serde_json::json!({ "order_id": order_id }))
            .send()
            .await
            .map_err(|err| PaymentClientError::Unavailable {
                detail: err.to_string(),
            })?;

        if !resp.status().is_success() {
            return Err(PaymentClientError::Unavailable {
                detail: format!("HTTP {}", resp.status()),
            });
        }

        Ok(())
    }

    async fn void(
        &self,
        payment_id: PaymentId,
        order_id: OrderId,
        reason: &str,
        idempotency_key: &str,
    ) -> Result<(), PaymentClientError> {
        let ep = self.endpoint.load();
        let url = format!(
            "{}/v1/payments/{}/void",
            ep.base_url.trim_end_matches('/'),
            payment_id
        );

        let mut builder = self
            .client
            .post(&url)
            .header("Idempotency-Key", idempotency_key);
        if let Some(ref token) = ep.secret {
            builder = builder.bearer_auth(token.expose());
        }

        let resp = builder
            .json(&VoidBody { order_id, reason })
            .send()
            .await
            .map_err(|err| PaymentClientError::Unavailable {
                detail: err.to_string(),
            })?;

        if !resp.status().is_success() {
            Err(PaymentClientError::Unavailable {
                detail: format!("HTTP {}", resp.status()),
            })?;
        }

        Ok(())
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_swap_updates_freightview_and_geo_in_place() {
        let client = Client::new();
        let fv = FreightviewAdapter::new(
            client.clone(),
            "http://127.0.0.1:9999".into(),
            RedactedSecret::new("old-key".into()),
        );
        fv.endpoint_handle().store(Arc::new(ProviderEndpoint {
            base_url: "https://api.freightview.com".into(),
            secret: Some(RedactedSecret::new("new-key".into())),
        }));
        let fv_loaded = fv.endpoint_handle().load();
        assert_eq!(fv_loaded.base_url, "https://api.freightview.com");
        assert_eq!(fv_loaded.secret.as_ref().unwrap().expose(), "new-key");

        let geo = HttpGeoHazardAdapter::new(
            client,
            "http://127.0.0.1:9999/rdi".into(),
            "http://127.0.0.1:9999/route".into(),
            RedactedSecret::new("geo-old".into()),
        );
        geo.endpoints_handle().store(Arc::new(GeoEndpoints {
            rdi_endpoint: "https://rdi.example.com/v1".into(),
            truck_routing_endpoint: "https://route.example.com/v1".into(),
            api_key: Some(RedactedSecret::new("geo-new".into())),
        }));
        let geo_loaded = geo.endpoints_handle().load();
        assert_eq!(geo_loaded.rdi_endpoint, "https://rdi.example.com/v1");
        assert_eq!(
            geo_loaded.truck_routing_endpoint,
            "https://route.example.com/v1"
        );
        assert_eq!(geo_loaded.api_key.as_ref().unwrap().expose(), "geo-new");
    }
}