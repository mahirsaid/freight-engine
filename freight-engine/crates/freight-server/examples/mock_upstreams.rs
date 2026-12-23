use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Router;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() {
    let app = Router::new()
        .route("/rdi", post(geo_rdi))
        .route("/route", post(geo_route))
        .route("/api/v1.0/rates", post(fv_rates))
        .route("/api/v1.0/shipments", post(fv_shipments))
        .route("/v1/payment_intents", post(stripe_intent))
        .route("/v1/payment_intents/{id}/capture", post(stripe_capture))
        .route("/v1/payment_intents/{id}/cancel", post(stripe_cancel));

    let listener = TcpListener::bind("127.0.0.1:9999")
        .await
        .expect("bind 127.0.0.1:9999");
    println!("Mock upstream listening on http://127.0.0.1:9999");
    axum::serve(listener, app).await.expect("serve failed");
}

async fn geo_rdi() -> impl IntoResponse {
    println!("-> POST /rdi");
    (
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"rdi":"Commercial","parcel_is_hoa_or_private_road":false,"parcel_is_under_construction":false,"hazards":[]}"#,
    )
}

async fn geo_route() -> impl IntoResponse {
    println!("-> POST /route");
    ([(header::CONTENT_TYPE, "application/json")], "[]")
}

async fn fv_rates() -> impl IntoResponse {
    println!("-> POST /api/v1.0/rates");
    (
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"offers":[{"carrier_code":"AVERITT_AIR","service_level":"Dedicated 53ft Air-Ride Conestoga","total_cents":185000,"transit_days":3,"uses_ltl_cross_dock":false}]}"#,
    )
}

async fn fv_shipments(body: String) -> impl IntoResponse {
    println!("-> POST /api/v1.0/shipments");
    if body.contains("REJECT_DISPATCH") {
        println!("   [mock] simulating 422 DispatchRejected");
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"error":"carrier_rejected","reason":"simulated dispatch rejection"}"#,
        )
    } else {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"pro_number":"PRO-99887766","pickup_window":"2026-12-18 08:00-12:00 EST"}"#,
        )
    }
}
async fn stripe_intent(body: String) -> impl IntoResponse {
    println!("-> POST /v1/payment_intents");
    let amount = body
        .split('&')
        .find_map(|kv| kv.strip_prefix("amount="))
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(195_000);
    let json = format!(r#"{{"id":"pi_mock_001","amount":{amount},"status":"requires_capture"}}"#);
    ([(header::CONTENT_TYPE, "application/json")], json)
}

async fn stripe_capture() -> impl IntoResponse {
    println!("-> POST /v1/payment_intents/{{id}}/capture");
    (
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"id":"pi_mock_001","status":"succeeded"}"#,
    )
}

async fn stripe_cancel() -> impl IntoResponse {
    println!("-> POST /v1/payment_intents/{{id}}/cancel");
    (
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"id":"pi_mock_001","status":"canceled"}"#,
    )
}
