//! The web layer: shared state, the router and what wraps every request (0014).

mod error;
mod host;

use axum::{
    Router,
    http::{HeaderValue, header},
    middleware,
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use sqlx::SqlitePool;
use tower_http::{
    catch_panic::CatchPanicLayer,
    csrf::CsrfLayer,
    trace::{DefaultMakeSpan, TraceLayer},
};
use tracing::Level;

use crate::{accounts, balances, budgets, categories, import, rules, transactions};

pub use error::{Error, render};

const CSS: &str = include_str!("../static/app.css");
const ICON_COIN_P: &str = include_str!("../static/icon.svg");
const HTMX: &str = include_str!("../static/htmx.min.js");

/// Everything comes from this server, and nothing may frame it.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; object-src 'none'; \
     base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// What handlers share. Cloning it is cheap, because the pool is a handle.
#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
}

/// The whole app, ready to serve or to call from a test.
pub fn router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/", get(|| async { Redirect::to("/accounts") }))
        .merge(accounts::routes::router())
        .merge(balances::routes::router())
        .merge(budgets::routes::router())
        .merge(categories::routes::router())
        .merge(import::routes::router())
        .merge(rules::routes::router())
        .merge(transactions::routes::router())
        .route("/static/app.css", get(|| async { asset("text/css", CSS) }))
        .route(
            "/static/icon.svg",
            get(|| async { asset("image/svg+xml", ICON_COIN_P) }),
        )
        .route(
            "/static/htmx.min.js",
            get(|| async { asset("text/javascript", HTMX) }),
        )
        .fallback(|| async { Error::NotFound })
        .with_state(state);

    with_middleware(routes)
}

/// Each layer wraps the ones above it, so a request meets the last one first.
fn with_middleware(routes: Router) -> Router {
    let trace = TraceLayer::new_for_http()
        .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
        .on_failure(()); // Error logs the cause itself.

    routes
        .layer(CatchPanicLayer::custom(|_| {
            Error::Internal("the handler panicked".into()).into_response()
        }))
        .layer(CsrfLayer::new().with_rejection_response(|_| Error::Forbidden.into_response()))
        .layer(middleware::from_fn(host::check))
        .layer(middleware::map_response(set_headers))
        .layer(trace)
}

async fn set_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn asset(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, content_type)], body)
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn a_panic_becomes_an_error_page() {
        async fn boom() {
            panic!("secret detail");
        }
        let app = with_middleware(Router::new().route("/", get(boom)));
        let request = Request::get("/")
            .header(header::HOST, "localhost")
            .body(Body::empty())
            .unwrap();

        let response = app.oneshot(request).await.unwrap();

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains(r#"<main id="main">"#), "{body}");
        assert!(!body.contains("secret detail"), "{body}");
    }
}
