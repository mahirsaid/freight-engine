use axum::http::header::AUTHORIZATION;
use axum::http::HeaderMap;
use payment_domain::secret::RedactedSecret;
use subtle::ConstantTimeEq;

use crate::error::PaymentApiError;

pub fn verify_service_bearer(
    headers: &HeaderMap,
    expected_token: &RedactedSecret,
) -> Result<(), PaymentApiError> {
    let raw = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or(PaymentApiError::Unauthorized {
            reason: "missing Authorization header",
        })?;

    let provided = raw
        .strip_prefix("Bearer ")
        .ok_or(PaymentApiError::Unauthorized {
            reason: "expected Bearer scheme",
        })?;

    let expected_bytes = expected_token.expose().as_bytes();
    let provided_bytes = provided.as_bytes();

    if expected_bytes.is_empty() || provided_bytes.len() != expected_bytes.len() {
        return Err(PaymentApiError::Unauthorized {
            reason: "invalid service token",
        });
    }

    if provided_bytes.ct_eq(expected_bytes).unwrap_u8() != 1 {
        return Err(PaymentApiError::Unauthorized {
            reason: "invalid service token",
        });
    }

    Ok(())
}

pub fn extract_idempotency_key<'a>(
    headers: &'a HeaderMap,
    fallback: Option<&'a str>,
) -> Result<&'a str, PaymentApiError> {
    if let Some(hdr) = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(hdr);
    }

    if let Some(body_key) = fallback.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(body_key);
    }

    Err(PaymentApiError::MissingIdempotencyKey)
}

#[cfg(test)]
mod tests {
    use axum::http::header::AUTHORIZATION;
    use axum::http::{HeaderMap, HeaderValue};
    use payment_domain::secret::RedactedSecret;

    use super::verify_service_bearer;
    use crate::error::PaymentApiError;

    #[test]
    fn bearer_token_verifies_in_constant_time() {
        let expected = RedactedSecret::new(String::from("svc_secret_987654"));
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_static("Bearer svc_secret_987654"),
        );

        assert!(verify_service_bearer(&headers, &expected).is_ok());

        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_static("Bearer svc_secret_000000"),
        );
        assert!(matches!(
            verify_service_bearer(&headers, &expected),
            Err(PaymentApiError::Unauthorized { .. })
        ));
    }
}