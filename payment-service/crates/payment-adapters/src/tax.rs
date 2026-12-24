use std::collections::HashMap;

use async_trait::async_trait;
use payment_core::error::TaxError;
use payment_core::ports::{TaxAndFeePort, TaxLineBreakdown, TaxQuoteRequest, TaxQuoteResult};
use payment_domain::secret::RedactedSecret;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use arc_swap::ArcSwap;
use crate::stripe::ProviderEndpoint;
fn validate_request(req: &TaxQuoteRequest) -> Result<(), TaxError> {
    if req.idempotency_key.trim().is_empty() {
        return Err(TaxError::InvalidInput {
            detail: String::from("idempotencyKey must not be empty"),
        });
    }
    if req.subtotal_cents < 0 {
        return Err(TaxError::InvalidInput {
            detail: String::from("subtotalCents must be non-negative"),
        });
    }
    if req.currency.trim().len() != 3 || !req.currency.is_ascii() {
        return Err(TaxError::InvalidInput {
            detail: String::from("currency must be a 3-letter ASCII ISO code"),
        });
    }
    if req.jurisdiction.country_code.trim().is_empty()
        || req.jurisdiction.region_code.trim().is_empty()
    {
        return Err(TaxError::InvalidInput {
            detail: String::from("countryCode and regionCode are required"),
        });
    }
    Ok(())
}

fn has_resale_exemption(req: &TaxQuoteRequest) -> bool {
    let Some(hook) = req.exemption.as_ref() else {
        return false;
    };
    hook.resale_cert_ref
        .as_deref()
        .is_some_and(|cert| !cert.trim().is_empty())
}

fn apply_bps(amount_cents: i64, rate_bps: u32) -> Result<i64, TaxError> {
    let scaled = i128::from(amount_cents)
        .checked_mul(i128::from(rate_bps))
        .ok_or_else(|| TaxError::InvalidInput {
            detail: String::from("tax calculation overflow"),
        })?;
    let rounded = scaled
        .checked_add(5_000)
        .and_then(|v| v.checked_div(10_000))
        .ok_or_else(|| TaxError::InvalidInput {
            detail: String::from("tax rounding overflow"),
        })?;

    i64::try_from(rounded).map_err(|_| TaxError::InvalidInput {
        detail: String::from("tax result exceeds i64 range"),
    })
}

/// Deterministic local adapter for dev/testing without external keys.
/// Key format in `region_rates_bps`: `"US-MI"` -> basis points (e.g. `600` = 6.00%).
/// Freight defaults to 0 bps when a jurisdiction is not configured.
#[derive(Debug, Clone, Default)]
pub struct StaticTaxAdapter {
    region_rates_bps: HashMap<String, u32>,
}

impl StaticTaxAdapter {
    pub fn new(region_rates_bps: HashMap<String, u32>) -> Self {
        Self { region_rates_bps }
    }
}

#[async_trait]
impl TaxAndFeePort for StaticTaxAdapter {
    async fn calculate_tax_and_fees(
        &self,
        req: &TaxQuoteRequest,
    ) -> Result<TaxQuoteResult, TaxError> {
        validate_request(req)?;

        let jurisdiction_code = format!(
            "{}-{}",
            req.jurisdiction.country_code.trim().to_ascii_uppercase(),
            req.jurisdiction.region_code.trim().to_ascii_uppercase(),
        );

        if has_resale_exemption(req) {
            return Ok(TaxQuoteResult {
                tax_total_cents: 0,
                fee_total_cents: 0,
                exemption_applied: true,
                provider_ref: String::from("static-exempt"),
                breakdown: vec![],
            });
        }

        let rate_bps = self
            .region_rates_bps
            .get(&jurisdiction_code)
            .copied()
            .unwrap_or(0);

        if rate_bps == 0 {
            return Ok(TaxQuoteResult {
                tax_total_cents: 0,
                fee_total_cents: 0,
                exemption_applied: false,
                provider_ref: String::from("static-zero"),
                breakdown: vec![],
            });
        }

        let tax_cents = apply_bps(req.subtotal_cents, rate_bps)?;

        Ok(TaxQuoteResult {
            tax_total_cents: tax_cents,
            fee_total_cents: 0,
            exemption_applied: false,
            provider_ref: format!("static-{jurisdiction_code}"),
            breakdown: vec![TaxLineBreakdown {
                label: String::from("Freight / Jurisdiction Tax"),
                amount_cents: tax_cents,
                jurisdiction_code,
            }],
        })
    }
}

/// Pluggable HTTP adapter for Avalara / SST-compatible tax endpoints.
/// Credentials are injected at startup via `RedactedSecret` and never logged.
#[derive(Clone)]
pub struct AvalaraTaxAdapter {
    client: Client,
    endpoint: Arc<ArcSwap<ProviderEndpoint>>,
}

impl AvalaraTaxAdapter {
    pub fn new(client: Client, endpoint_url: String, api_token: RedactedSecret) -> Self {
        Self {
            client,
            endpoint: Arc::new(ArcSwap::from_pointee(ProviderEndpoint {
                base_url: endpoint_url,
                secret: Some(api_token),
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
#[serde(rename_all = "camelCase")]
struct RemoteTaxPayload<'a> {
    idempotency_key: &'a str,
    subtotal_cents: i64,
    currency: &'a str,
    country_code: &'a str,
    region_code: &'a str,
    postal_code: Option<&'a str>,
    resale_cert_ref: Option<&'a str>,
    entity_use_code: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteTaxResponse {
    tax_total_cents: i64,
    fee_total_cents: i64,
    exemption_applied: bool,
    provider_ref: String,
    breakdown: Vec<TaxLineBreakdown>,
}

#[async_trait]
impl TaxAndFeePort for AvalaraTaxAdapter {
    async fn calculate_tax_and_fees(
        &self,
        req: &TaxQuoteRequest,
    ) -> Result<TaxQuoteResult, TaxError> {
        validate_request(req)?;

        let payload = RemoteTaxPayload {
            idempotency_key: &req.idempotency_key,
            subtotal_cents: req.subtotal_cents,
            currency: &req.currency,
            country_code: &req.jurisdiction.country_code,
            region_code: &req.jurisdiction.region_code,
            postal_code: req.jurisdiction.postal_code.as_deref(),
            resale_cert_ref: req
                .exemption
                .as_ref()
                .and_then(|e| e.resale_cert_ref.as_deref()),
            entity_use_code: req
                .exemption
                .as_ref()
                .and_then(|e| e.entity_use_code.as_deref()),
        };
let ep = self.endpoint.load();
        let mut builder = self
            .client
            .post(&ep.base_url)
            .header("Idempotency-Key", &req.idempotency_key);
        if let Some(ref token) = ep.secret {
            builder = builder.bearer_auth(token.expose());
        }

        let response = builder
            .json(&payload)
            .send()
            .await
            .map_err(|e| TaxError::Unavailable {
                detail: e.to_string(),
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(TaxError::Rejected {
                code: status.as_u16().to_string(),
                message: String::from("tax provider returned non-success status"),
            });
        }

        let body: RemoteTaxResponse = response
            .json()
            .await
            .map_err(|e| TaxError::Unavailable {
                detail: e.to_string(),
            })?;

        Ok(TaxQuoteResult {
            tax_total_cents: body.tax_total_cents,
            fee_total_cents: body.fee_total_cents,
            exemption_applied: body.exemption_applied,
            provider_ref: body.provider_ref,
            breakdown: body.breakdown,
        })
    }
}