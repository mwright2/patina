use axum::{
    extract::Request,
    http::{HeaderMap, header},
    middleware::Next,
    response::Response,
};

use super::Error;

const ALLOWED: [&str; 2] = ["localhost", "127.0.0.1"];

/// Refuses requests addressed to any other name. This stops DNS rebinding,
/// where a website points its own domain at 127.0.0.1 to read the app (0014).
pub async fn check(headers: HeaderMap, request: Request, next: Next) -> Result<Response, Error> {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let name = host.split_once(':').map_or(host, |(name, _port)| name);

    if ALLOWED.contains(&name) {
        Ok(next.run(request).await)
    } else {
        Err(Error::Forbidden)
    }
}
