use payment_core::error::PaymentCoreError;
use payment_core::ports::{PaymentProcessorPort, ProcessorAuthReceipt};
use payment_domain::model::{AuthorizeCommand, ProcessorKind};
use payment_domain::secret::RedactedSecret;
use reqwest::{Client, StatusCode};
use serde::Deserialize;

#[derive(Clone)]
pub struct StripeConnectAdapter {
    pub client: Client,
    pub base_url: String,
    pub secret_key: RedactedSecret,
}

#[derive(Deserialize)]
struct StripePaymentIntentDto {
    id: String,
    amount: i64,
    status: String,
}

#[derive(Deserialize)]
struct StripeErrorEnvelope {
    error: Option<StripeErrorDetail>,
}

#[derive(Deserialize)]
struct StripeErrorDetail {
    message: Option<String>,
}

impl PaymentProcessorPort for StripeConnectAdapter {
    fn processor_kind(&self) -> ProcessorKind {
        ProcessorKind::StripeConnect
    }

    async fn authorize_hold(
        &self,
        cmd: &AuthorizeCommand,
        idempotency_key: &str,
    ) -> Result<ProcessorAuthReceipt, PaymentCoreError> {
        let url = format!("{}/v1/payment_intents", self.base_url.trim_end_matches('/'));
        let amount_str = cmd.amount_cents.to_string();
        let order_str = cmd.order_id.to_string();
        let quote_str = cmd.quote_id.to_string();

        let params = [
            ("amount", amount_str.as_str()),
            ("currency", "usd"),
            ("payment_method", cmd.payment_token.as_str()),
            ("capture_method", "manual"),
            ("confirm", "true"),
            ("automatic_payment_methods[enabled]", "true"),
            ("automatic_payment_methods[allow_redirects]", "never"),
            ("metadata[order_id]", order_str.as_str()),
            ("metadata[quote_id]", quote_str.as_str()),
        ];

        let resp = self
            .client
            .post(&url)
            .bearer_auth(self.secret_key.expose())
            .header("Idempotency-Key", idempotency_key)
            .form(&params)
            .send()
            .await
            .map_err(|err| PaymentCoreError::ProcessorUnavailable {
                processor: "StripeConnect",
                detail: err.to_string(),
            })?;

        if resp.status() == StatusCode::PAYMENT_REQUIRED || resp.status() == StatusCode::BAD_REQUEST
        {
            let detail = extract_stripe_error(resp).await;
            return Err(PaymentCoreError::ProcessorDeclined { reason: detail });
        }

        if !resp.status().is_success() {
            return Err(PaymentCoreError::ProcessorUnavailable {
                processor: "StripeConnect",
                detail: format!("HTTP {}", resp.status()),
            });
        }

        let intent: StripePaymentIntentDto =
            resp.json()
                .await
                .map_err(|err| PaymentCoreError::ProcessorUnavailable {
                    processor: "StripeConnect",
                    detail: err.to_string(),
                })?;

        if intent.status != "requires_capture" && intent.status != "succeeded" {
            return Err(PaymentCoreError::ProcessorDeclined {
                reason: format!("unexpected PaymentIntent status '{}'", intent.status),
            });
        }

        Ok(ProcessorAuthReceipt {
            processor: ProcessorKind::StripeConnect,
            external_auth_ref: intent.id,
            authorized_cents: intent.amount,
        })
    }

    async fn capture(
        &self,
        external_auth_ref: &str,
        amount_cents: i64,
        idempotency_key: &str,
    ) -> Result<(), PaymentCoreError> {
        let url = format!(
            "{}/v1/payment_intents/{}/capture",
            self.base_url.trim_end_matches('/'),
            external_auth_ref
        );
        let amount_str = amount_cents.to_string();

        let resp = self
            .client
            .post(&url)
            .bearer_auth(self.secret_key.expose())
            .header("Idempotency-Key", idempotency_key)
            .form(&[("amount_to_capture", amount_str.as_str())])
            .send()
            .await
            .map_err(|err| PaymentCoreError::ProcessorUnavailable {
                processor: "StripeConnect",
                detail: err.to_string(),
            })?;

        if !resp.status().is_success() {
            return Err(PaymentCoreError::ProcessorUnavailable {
                processor: "StripeConnect",
                detail: format!("HTTP {}", resp.status()),
            });
        }

        Ok(())
    }

    async fn void(
        &self,
        external_auth_ref: &str,
        _reason: &str,
        idempotency_key: &str,
    ) -> Result<(), PaymentCoreError> {
        let url = format!(
            "{}/v1/payment_intents/{}/cancel",
            self.base_url.trim_end_matches('/'),
            external_auth_ref
        );

        let resp = self
            .client
            .post(&url)
            .bearer_auth(self.secret_key.expose())
            .header("Idempotency-Key", idempotency_key)
            .form(&[("cancellation_reason", "requested_by_customer")])
            .send()
            .await
            .map_err(|err| PaymentCoreError::ProcessorUnavailable {
                processor: "StripeConnect",
                detail: err.to_string(),
            })?;

        if !resp.status().is_success() {
            return Err(PaymentCoreError::ProcessorUnavailable {
                processor: "StripeConnect",
                detail: format!("HTTP {}", resp.status()),
            });
        }

        Ok(())
    }
}

async fn extract_stripe_error(resp: reqwest::Response) -> String {
    match resp.json::<StripeErrorEnvelope>().await {
        Ok(env) => env
            .error
            .and_then(|e| e.message)
            .unwrap_or_else(|| String::from("payment declined by processor")),
        Err(_) => String::from("payment declined by processor"),
    }
}