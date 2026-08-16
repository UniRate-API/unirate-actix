//! Integration tests for the `unirate-actix` handlers.
//!
//! Each test spins up a `wiremock::MockServer` standing in for the upstream
//! UniRate API, points a `unirate_api::Client` at it, builds an Actix `App`
//! wired via `configure`, and drives requests through `actix_web::test`. No
//! network access.

use std::time::Duration;

use actix_web::{test, web, App};
use serde_json::Value;
use unirate_actix::configure;
use unirate_api::Client;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Build a `web::Data<Client>` whose client points at the given mock upstream.
fn client_for(server: &MockServer) -> web::Data<Client> {
    let client = Client::builder("test-key")
        .base_url(server.uri())
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client builds");
    web::Data::new(client)
}

/// Fire a single GET request through a fresh app and return (status, JSON body).
///
/// `data` carries the `Client` (usually from [`client_for`]); building the app
/// inline keeps each test's service self-contained.
async fn call(data: web::Data<Client>, uri: &str) -> (u16, Value) {
    let app = test::init_service(App::new().app_data(data).configure(configure)).await;
    let req = test::TestRequest::get().uri(uri).to_request();
    let resp = test::call_service(&app, req).await;
    let status = resp.status().as_u16();
    let bytes = test::read_body(resp).await;
    // Successful and mapped-error bodies are JSON; extractor rejections
    // (e.g. a missing required query param) come back as plain text, so fall
    // back to `Null` rather than panicking.
    let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

/// Mount a single stub responding to every GET with the given status/body.
async fn stub(server: &MockServer, status: u16, body: &str) {
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .mount(server)
        .await;
}

// ---------------------------------------------------------------------------
// Happy paths
// ---------------------------------------------------------------------------

#[actix_web::test]
async fn rate_single_returns_rate() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/rates"))
        .and(query_param("from", "USD"))
        .and(query_param("to", "EUR"))
        .and(query_param("api_key", "test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"rate": 0.9321}"#))
        .expect(1)
        .mount(&server)
        .await;

    let (status, body) = call(client_for(&server), "/rate?from=usd&to=eur").await;
    assert_eq!(status, 200);
    assert_eq!(body["from"], "USD");
    assert_eq!(body["to"], "EUR");
    assert!((body["rate"].as_f64().unwrap() - 0.9321).abs() < 1e-6);
}

#[actix_web::test]
async fn rate_without_to_returns_all_rates() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/rates"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"rates": {"EUR": 0.9, "GBP": "0.8"}}"#),
        )
        .mount(&server)
        .await;

    let (status, body) = call(client_for(&server), "/rate?from=USD").await;
    assert_eq!(status, 200);
    assert_eq!(body["from"], "USD");
    assert!((body["rates"]["EUR"].as_f64().unwrap() - 0.9).abs() < 1e-6);
    assert!((body["rates"]["GBP"].as_f64().unwrap() - 0.8).abs() < 1e-6);
}

#[actix_web::test]
async fn rate_defaults_from_to_usd() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/rates"))
        .and(query_param("from", "USD"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"rates": {"EUR": 0.9}}"#))
        .expect(1)
        .mount(&server)
        .await;

    // No `from` supplied → should default to USD.
    let (status, body) = call(client_for(&server), "/rate").await;
    assert_eq!(status, 200);
    assert_eq!(body["from"], "USD");
}

#[actix_web::test]
async fn convert_returns_result() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/convert"))
        .and(query_param("from", "USD"))
        .and(query_param("to", "EUR"))
        .and(query_param("amount", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"result": 93.21}"#))
        .expect(1)
        .mount(&server)
        .await;

    let (status, body) = call(client_for(&server), "/convert?from=usd&to=eur&amount=100").await;
    assert_eq!(status, 200);
    assert_eq!(body["from"], "USD");
    assert_eq!(body["to"], "EUR");
    assert!((body["amount"].as_f64().unwrap() - 100.0).abs() < 1e-6);
    assert!((body["result"].as_f64().unwrap() - 93.21).abs() < 0.01);
}

#[actix_web::test]
async fn convert_defaults_amount_to_one() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/convert"))
        .and(query_param("amount", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"result": 0.93}"#))
        .expect(1)
        .mount(&server)
        .await;

    let (status, body) = call(client_for(&server), "/convert?to=EUR").await;
    assert_eq!(status, 200);
    assert!((body["amount"].as_f64().unwrap() - 1.0).abs() < 1e-6);
}

#[actix_web::test]
async fn convert_missing_to_is_400() {
    // `to` is required; Actix's Query rejection returns 400 before we hit the
    // client.
    let server = MockServer::start().await;
    // No upstream call expected.
    let (status, _body) = call(client_for(&server), "/convert?from=USD").await;
    assert_eq!(status, 400);
}

#[actix_web::test]
async fn currencies_returns_list() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/currencies"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"currencies": ["USD", "EUR", "GBP", "BTC"]}"#),
        )
        .mount(&server)
        .await;

    let (status, body) = call(client_for(&server), "/currencies").await;
    assert_eq!(status, 200);
    assert_eq!(
        body["currencies"],
        serde_json::json!(["USD", "EUR", "GBP", "BTC"])
    );
}

#[actix_web::test]
async fn vat_single_country_returns_rate() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/vat/rates"))
        .and(query_param("country", "DE"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"country": "DE", "vat_data": {"country_code": "DE", "country_name": "Germany", "vat_rate": 19.0}}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let (status, body) = call(client_for(&server), "/vat?country=de").await;
    assert_eq!(status, 200);
    assert_eq!(body["country"], "DE");
    assert!((body["vat_data"]["vat_rate"].as_f64().unwrap() - 19.0).abs() < 1e-6);
}

#[actix_web::test]
async fn vat_all_countries_returns_map() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/vat/rates"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"date": "2026-01-22", "total_countries": 2, "vat_rates": {"DE": {"country_code": "DE", "country_name": "Germany", "vat_rate": 19.0}, "FR": {"country_code": "FR", "country_name": "France", "vat_rate": 20.0}}}"#,
        ))
        .mount(&server)
        .await;

    let (status, body) = call(client_for(&server), "/vat").await;
    assert_eq!(status, 200);
    assert_eq!(body["total_countries"], 2);
    assert!((body["vat_rates"]["FR"]["vat_rate"].as_f64().unwrap() - 20.0).abs() < 1e-6);
}

// ---------------------------------------------------------------------------
// Error mapping — one per status
// ---------------------------------------------------------------------------

#[actix_web::test]
async fn upstream_400_maps_to_400() {
    let server = MockServer::start().await;
    stub(&server, 400, "").await;
    let (status, body) = call(client_for(&server), "/rate?from=USD&to=EUR").await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["status"], 400);
    assert_eq!(body["error"]["message"], "Invalid request parameters");
}

#[actix_web::test]
async fn upstream_401_maps_to_401() {
    let server = MockServer::start().await;
    stub(&server, 401, "").await;
    let (status, body) = call(client_for(&server), "/rate?from=USD&to=EUR").await;
    assert_eq!(status, 401);
    assert_eq!(body["error"]["status"], 401);
    assert_eq!(body["error"]["message"], "Missing or invalid API key");
}

#[actix_web::test]
async fn upstream_403_maps_to_403_pro_gated() {
    let server = MockServer::start().await;
    stub(
        &server,
        403,
        r#"{"error": "Historical data access requires a Pro subscription"}"#,
    )
    .await;
    let (status, body) = call(client_for(&server), "/rate?from=USD&to=EUR").await;
    assert_eq!(status, 403);
    assert_eq!(body["error"]["status"], 403);
    assert_eq!(
        body["error"]["message"],
        "Endpoint requires a Pro subscription"
    );
}

#[actix_web::test]
async fn upstream_404_maps_to_404() {
    let server = MockServer::start().await;
    stub(&server, 404, "").await;
    let (status, body) = call(client_for(&server), "/rate?from=USD&to=ZZZ").await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["status"], 404);
    assert_eq!(
        body["error"]["message"],
        "Currency not found or no data available"
    );
}

#[actix_web::test]
async fn upstream_429_maps_to_429() {
    let server = MockServer::start().await;
    stub(&server, 429, "").await;
    let (status, body) = call(client_for(&server), "/rate?from=USD&to=EUR").await;
    assert_eq!(status, 429);
    assert_eq!(body["error"]["status"], 429);
    assert_eq!(body["error"]["message"], "Rate limit exceeded");
}

#[actix_web::test]
async fn upstream_503_maps_to_503() {
    let server = MockServer::start().await;
    stub(&server, 503, "").await;
    let (status, body) = call(client_for(&server), "/currencies").await;
    assert_eq!(status, 503);
    assert_eq!(body["error"]["status"], 503);
    assert_eq!(body["error"]["message"], "Service unavailable");
}

#[actix_web::test]
async fn upstream_500_maps_through_with_body() {
    let server = MockServer::start().await;
    stub(&server, 500, r#"{"error": "boom"}"#).await;
    let (status, body) = call(client_for(&server), "/currencies").await;
    assert_eq!(status, 500);
    assert_eq!(body["error"]["status"], 500);
    assert!(body["error"]["message"].as_str().unwrap().contains("boom"));
}

#[actix_web::test]
async fn transport_error_maps_to_502() {
    // Point the client at a port nothing is listening on → the upstream call
    // fails at the transport layer, which we surface as 502 Bad Gateway.
    let client = Client::builder("test-key")
        .base_url("http://127.0.0.1:1")
        .timeout(Duration::from_secs(2))
        .build()
        .expect("client builds");
    let (status, body) = call(web::Data::new(client), "/currencies").await;
    assert_eq!(status, 502);
    assert_eq!(body["error"]["status"], 502);
}

#[actix_web::test]
async fn unknown_route_is_404() {
    let server = MockServer::start().await;
    let (status, _body) = call(client_for(&server), "/nope").await;
    assert_eq!(status, 404);
}
