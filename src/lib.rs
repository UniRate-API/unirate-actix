//! # unirate-actix
//!
//! [Actix Web](https://actix.rs) integration for the
//! [UniRate API](https://unirateapi.com) — free, real-time currency exchange
//! rates, conversion, and VAT rates.
//!
//! This crate provides a [`configure`] function (and a [`scope`] factory) that
//! register four `GET` handlers on top of the official
//! [`unirate_api::Client`]:
//!
//! | Route         | Query params            | Backing client call                              |
//! |---------------|-------------------------|--------------------------------------------------|
//! | `/rate`       | `from`, `to`            | [`Client::get_rate`] / [`Client::get_all_rates`] |
//! | `/convert`    | `from`, `to`, `amount`  | [`Client::convert`]                              |
//! | `/currencies` | —                       | [`Client::get_supported_currencies`]             |
//! | `/vat`        | `country` (optional)    | [`Client::get_vat_rate`] / [`Client::get_vat_rates`] |
//!
//! The [`Client`] is pulled from application state
//! ([`web::Data<Client>`](actix_web::web::Data)), so register one with
//! [`App::app_data`](actix_web::App::app_data). UniRate errors are mapped to the
//! matching HTTP status with a JSON error body via [`ApiError`].
//!
//! ## Client sourcing
//!
//! The UniRate HTTP client itself is **not** re-implemented here — this crate
//! depends on the published [`unirate-api`](https://crates.io/crates/unirate-api)
//! crate (`unirate_api::Client`) and only adds the Actix wiring. That keeps the
//! client parity in one place and this crate small.
//!
//! ## Quick start
//!
//! ```no_run
//! use actix_web::{web, App, HttpServer};
//! use unirate_actix::configure;
//! use unirate_api::Client;
//!
//! #[actix_web::main]
//! async fn main() -> std::io::Result<()> {
//!     let client = Client::new(std::env::var("UNIRATE_API_KEY").unwrap());
//!     let data = web::Data::new(client);
//!
//!     HttpServer::new(move || {
//!         App::new()
//!             .app_data(data.clone())
//!             .configure(configure)
//!     })
//!     .bind(("127.0.0.1", 8080))?
//!     .run()
//!     .await
//! }
//! ```
//!
//! ## Mounting under a prefix
//!
//! Use [`scope`] to nest the routes under a path prefix:
//!
//! ```no_run
//! use actix_web::{web, App};
//! use unirate_actix::scope;
//! use unirate_api::Client;
//!
//! let data = web::Data::new(Client::new("your-api-key"));
//! let app = App::new()
//!     .app_data(data)
//!     .service(scope("/currency"));
//! // now GET /currency/rate, /currency/convert, ...
//! ```

#![deny(missing_debug_implementations)]
#![warn(rust_2018_idioms)]

use std::collections::HashMap;

use actix_web::{
    http::StatusCode,
    web::{self, ServiceConfig},
    HttpResponse, Responder, ResponseError, Scope,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use unirate_api::{Client, UniRateError, VatRate, VatRateResponse, VatRatesResponse};

/// Register the UniRate routes on an Actix [`ServiceConfig`].
///
/// Pass this to [`App::configure`](actix_web::App::configure) (or
/// [`web::scope(..).configure(..)`](actix_web::web::scope)). It mounts the four
/// `GET` routes at the config's current root. The handlers read the
/// [`Client`] from [`web::Data<Client>`](actix_web::web::Data), so register one
/// with [`App::app_data`](actix_web::App::app_data).
///
/// Routes:
/// - `GET /rate?from=USD&to=EUR` — single rate. Omit `to` to get every rate for
///   `from` as a `{ "rates": { .. } }` map.
/// - `GET /convert?from=USD&to=EUR&amount=100` — converted amount.
/// - `GET /currencies` — list of supported currency codes.
/// - `GET /vat?country=DE` — VAT for one country. Omit `country` for all.
pub fn configure(cfg: &mut ServiceConfig) {
    cfg.route("/rate", web::get().to(rate_handler))
        .route("/convert", web::get().to(convert_handler))
        .route("/currencies", web::get().to(currencies_handler))
        .route("/vat", web::get().to(vat_handler));
}

/// Build an Actix [`Scope`] holding the UniRate routes under `prefix`.
///
/// A convenience wrapper over [`configure`] for when you want the routes
/// mounted under a path prefix, e.g. `scope("/currency")` exposes
/// `GET /currency/rate`, `GET /currency/convert`, etc. The [`Client`] is still
/// read from [`web::Data<Client>`](actix_web::web::Data).
pub fn scope(prefix: &str) -> Scope {
    web::scope(prefix).configure(configure)
}

// ---------------------------------------------------------------------------
// Query param types
// ---------------------------------------------------------------------------

/// Query params for `GET /rate`.
#[derive(Debug, Deserialize)]
pub struct RateParams {
    /// Base currency. Defaults to `USD` when omitted.
    #[serde(default = "default_usd")]
    pub from: String,
    /// Target currency. When omitted, all rates for `from` are returned.
    #[serde(default)]
    pub to: Option<String>,
}

/// Query params for `GET /convert`.
#[derive(Debug, Deserialize)]
pub struct ConvertParams {
    /// Source currency. Defaults to `USD` when omitted.
    #[serde(default = "default_usd")]
    pub from: String,
    /// Target currency (required).
    pub to: String,
    /// Amount to convert. Defaults to `1`.
    #[serde(default = "default_amount")]
    pub amount: f64,
}

/// Query params for `GET /vat`.
#[derive(Debug, Deserialize)]
pub struct VatParams {
    /// ISO-3166 alpha-2 country code. When omitted, all countries are returned.
    #[serde(default)]
    pub country: Option<String>,
}

fn default_usd() -> String {
    "USD".to_string()
}

fn default_amount() -> f64 {
    1.0
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

async fn rate_handler(
    client: web::Data<Client>,
    params: web::Query<RateParams>,
) -> Result<HttpResponse, ApiError> {
    let params = params.into_inner();
    match params.to {
        Some(to) => {
            let rate = client.get_rate(&params.from, &to).await?;
            Ok(HttpResponse::Ok().json(json!({
                "from": params.from.to_uppercase(),
                "to": to.to_uppercase(),
                "rate": rate,
            })))
        }
        None => {
            let rates: HashMap<String, f64> = client.get_all_rates(&params.from).await?;
            Ok(HttpResponse::Ok().json(json!({
                "from": params.from.to_uppercase(),
                "rates": rates,
            })))
        }
    }
}

async fn convert_handler(
    client: web::Data<Client>,
    params: web::Query<ConvertParams>,
) -> Result<impl Responder, ApiError> {
    let params = params.into_inner();
    let result = client
        .convert(params.amount, &params.from, &params.to)
        .await?;
    Ok(web::Json(ConvertResponse {
        from: params.from.to_uppercase(),
        to: params.to.to_uppercase(),
        amount: params.amount,
        result,
    }))
}

async fn currencies_handler(client: web::Data<Client>) -> Result<impl Responder, ApiError> {
    let currencies = client.get_supported_currencies().await?;
    Ok(web::Json(CurrenciesResponse { currencies }))
}

async fn vat_handler(
    client: web::Data<Client>,
    params: web::Query<VatParams>,
) -> Result<HttpResponse, ApiError> {
    match params.into_inner().country {
        Some(country) => {
            let resp = client.get_vat_rate(&country).await?;
            Ok(HttpResponse::Ok().json(VatCountry::from(resp)))
        }
        None => {
            let resp = client.get_vat_rates().await?;
            Ok(HttpResponse::Ok().json(VatAll::from(resp)))
        }
    }
}

// ---------------------------------------------------------------------------
// Response bodies
// ---------------------------------------------------------------------------

/// Body of a successful `GET /convert`.
#[derive(Debug, Serialize)]
pub struct ConvertResponse {
    /// Source currency (uppercased).
    pub from: String,
    /// Target currency (uppercased).
    pub to: String,
    /// The input amount.
    pub amount: f64,
    /// The converted amount.
    pub result: f64,
}

/// Body of a successful `GET /currencies`.
#[derive(Debug, Serialize)]
pub struct CurrenciesResponse {
    /// Supported currency codes.
    pub currencies: Vec<String>,
}

/// VAT rate for a single country, as returned in a JSON response.
///
/// The `unirate-api` [`VatRate`] type only derives `Deserialize`, so this
/// serializable mirror is used for the outgoing HTTP body.
#[derive(Debug, Serialize)]
pub struct VatRateBody {
    /// ISO-3166 alpha-2 country code, when supplied by the upstream API.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
    /// Human-readable country name, when supplied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country_name: Option<String>,
    /// VAT rate as a percentage (e.g. `19.0`).
    pub vat_rate: f64,
}

impl From<VatRate> for VatRateBody {
    fn from(v: VatRate) -> Self {
        VatRateBody {
            country_code: v.country_code,
            country_name: v.country_name,
            vat_rate: v.vat_rate,
        }
    }
}

/// Body of a successful `GET /vat?country=XX`.
#[derive(Debug, Serialize)]
pub struct VatCountry {
    /// Echoed country code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// The country's VAT detail.
    pub vat_data: VatRateBody,
}

impl From<VatRateResponse> for VatCountry {
    fn from(r: VatRateResponse) -> Self {
        VatCountry {
            country: r.country,
            vat_data: r.vat_data.into(),
        }
    }
}

/// Body of a successful `GET /vat` (all countries).
#[derive(Debug, Serialize)]
pub struct VatAll {
    /// Snapshot date, when provided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// Number of countries in the response.
    pub total_countries: u32,
    /// Per-country VAT rates keyed by ISO-3166 alpha-2 code.
    pub vat_rates: HashMap<String, VatRateBody>,
}

impl From<VatRatesResponse> for VatAll {
    fn from(r: VatRatesResponse) -> Self {
        VatAll {
            date: r.date,
            total_countries: r.total_countries,
            vat_rates: r
                .vat_rates
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Error mapping
// ---------------------------------------------------------------------------

/// Wraps a [`UniRateError`] and turns it into an HTTP response via Actix's
/// [`ResponseError`].
///
/// The status code follows the UniRate error → HTTP mapping:
///
/// | UniRate error                    | HTTP status |
/// |----------------------------------|-------------|
/// | `InvalidDate`                    | 400 Bad Request |
/// | `Authentication`                 | 401 Unauthorized |
/// | `Api { status: 403, .. }`        | 403 Forbidden (Pro-gated) |
/// | `InvalidCurrency`                | 404 Not Found |
/// | `RateLimit`                      | 429 Too Many Requests |
/// | `Api { status: 503, .. }`        | 503 Service Unavailable |
/// | `Api { status, .. }` (other)     | that status |
/// | `Http` / `Json` (transport)      | 502 Bad Gateway |
#[derive(Debug)]
pub struct ApiError(pub UniRateError);

impl From<UniRateError> for ApiError {
    fn from(err: UniRateError) -> Self {
        ApiError(err)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for ApiError {}

impl ApiError {
    /// Compute the outgoing (status, message) pair for this error.
    fn parts(&self) -> (StatusCode, String) {
        match &self.0 {
            UniRateError::InvalidDate => (
                StatusCode::BAD_REQUEST,
                "Invalid request parameters".to_string(),
            ),
            UniRateError::Authentication => (
                StatusCode::UNAUTHORIZED,
                "Missing or invalid API key".to_string(),
            ),
            UniRateError::InvalidCurrency => (
                StatusCode::NOT_FOUND,
                "Currency not found or no data available".to_string(),
            ),
            UniRateError::RateLimit => (
                StatusCode::TOO_MANY_REQUESTS,
                "Rate limit exceeded".to_string(),
            ),
            UniRateError::Api { status, body } => {
                let code = StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_GATEWAY);
                let message = match *status {
                    403 => "Endpoint requires a Pro subscription".to_string(),
                    503 => "Service unavailable".to_string(),
                    _ if body.is_empty() => format!("Upstream API error (status {status})"),
                    _ => body.clone(),
                };
                (code, message)
            }
            // Transport / decode failures are our side of the fence — the
            // upstream call never completed cleanly, so surface a 502.
            UniRateError::Http(_) | UniRateError::Json(_) => (
                StatusCode::BAD_GATEWAY,
                "Failed to reach the UniRate API".to_string(),
            ),
            // `UniRateError` is `#[non_exhaustive]`; be defensive.
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Unexpected error".to_string(),
            ),
        }
    }
}

impl ResponseError for ApiError {
    fn status_code(&self) -> StatusCode {
        self.parts().0
    }

    fn error_response(&self) -> HttpResponse {
        let (status, message) = self.parts();
        HttpResponse::build(status).json(json!({
            "error": {
                "status": status.as_u16(),
                "message": message,
            }
        }))
    }
}
