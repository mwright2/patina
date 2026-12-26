use axum::{
    body::{Body, to_bytes},
    http::{Request, Response, StatusCode, header, request::Builder},
};
use patina::web::{self, AppState};
use sqlx::SqlitePool;
use tower::ServiceExt;

/// A request as a browser on this PC would address it.
pub fn request(method: &str, uri: &str) -> Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "localhost:7284")
}

/// Runs one request through the whole app, without opening a port.
pub async fn send(pool: &SqlitePool, request: Request<Body>) -> Response<Body> {
    let app = web::router(AppState { pool: pool.clone() });
    app.oneshot(request).await.unwrap()
}

/// Gets a page, returning its status and HTML.
pub async fn get(pool: &SqlitePool, uri: &str) -> (StatusCode, String) {
    let request = request("GET", uri).body(Body::empty()).unwrap();
    read(send(pool, request).await).await
}

pub async fn read(response: Response<Body>) -> (StatusCode, String) {
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}
