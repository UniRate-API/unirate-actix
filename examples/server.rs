//! Runnable Actix Web server exposing the UniRate routes.
//!
//! Usage:
//!
//! ```bash
//! UNIRATE_API_KEY=your-key cargo run --example server
//! ```
//!
//! Then, in another terminal:
//!
//! ```bash
//! curl 'http://127.0.0.1:8080/rate?from=USD&to=EUR'
//! curl 'http://127.0.0.1:8080/convert?from=USD&to=EUR&amount=100'
//! curl 'http://127.0.0.1:8080/currencies'
//! curl 'http://127.0.0.1:8080/vat?country=DE'
//! ```

use actix_web::{web, App, HttpServer};
use unirate_actix::configure;
use unirate_api::Client;

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let key = std::env::var("UNIRATE_API_KEY")
        .map_err(|_| std::io::Error::other("UNIRATE_API_KEY must be set to run this example"))?;

    let data = web::Data::new(Client::new(key));

    let addr = ("127.0.0.1", 8080);
    println!("UniRate Actix Web server listening on http://127.0.0.1:8080");
    println!("Try: curl 'http://127.0.0.1:8080/rate?from=USD&to=EUR'");

    HttpServer::new(move || App::new().app_data(data.clone()).configure(configure))
        .bind(addr)?
        .run()
        .await
}
