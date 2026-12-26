mod common;

use axum::{
    body::Body,
    http::{StatusCode, header},
};
use common::{get, read, request, send};
use sqlx::SqlitePool;

#[sqlx::test]
async fn start_page_redirects_to_accounts(pool: SqlitePool) {
    let request = request("GET", "/").body(Body::empty()).unwrap();
    let response = send(&pool, request).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/accounts");
}

#[sqlx::test]
async fn unknown_address_is_a_not_found_page(pool: SqlitePool) {
    let (status, body) = get(&pool, "/nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Every page needs #main, because htmx swaps that element.
    assert!(body.contains(r#"<main id="main">"#), "{body}");
}

#[sqlx::test]
async fn internal_errors_hide_the_details(pool: SqlitePool) {
    sqlx::raw_sql("INSERT INTO accounts (name, kind) VALUES ('   ', 'cash')")
        .execute(&pool)
        .await
        .unwrap();

    let (status, body) = get(&pool, "/accounts").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body.contains("Something went wrong"), "{body}");
    assert!(!body.contains("blank name"), "{body}");
}

#[sqlx::test]
async fn static_files_are_served_with_their_type(pool: SqlitePool) {
    for (uri, content_type) in [
        ("/static/app.css", "text/css"),
        ("/static/icon.svg", "image/svg+xml"),
        ("/static/htmx.min.js", "text/javascript"),
    ] {
        let request = request("GET", uri).body(Body::empty()).unwrap();
        let response = send(&pool, request).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
    }
}

#[sqlx::test]
async fn every_response_has_the_security_headers(pool: SqlitePool) {
    for uri in ["/accounts", "/nope", "/static/app.css"] {
        let request = request("GET", uri).body(Body::empty()).unwrap();
        let response = send(&pool, request).await;
        let headers = response.headers();
        let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(policy.contains("default-src 'self'"), "{uri}: {policy}");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    }
}

#[sqlx::test]
async fn only_local_host_names_are_answered(pool: SqlitePool) {
    for (host, expected) in [
        ("localhost:7284", StatusCode::OK),
        ("127.0.0.1:7284", StatusCode::OK),
        ("localhost", StatusCode::OK),
        ("evil.example:7284", StatusCode::FORBIDDEN),
        ("localhost.evil.example", StatusCode::FORBIDDEN),
        ("", StatusCode::FORBIDDEN),
    ] {
        let mut request = request("GET", "/accounts").body(Body::empty()).unwrap();
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        assert_eq!(send(&pool, request).await.status(), expected, "{host:?}");
    }
}

#[sqlx::test]
async fn posts_from_other_sites_are_refused(pool: SqlitePool) {
    for (name, value, expected) in [
        ("sec-fetch-site", "same-origin", StatusCode::SEE_OTHER),
        ("sec-fetch-site", "cross-site", StatusCode::FORBIDDEN),
        // Another program on this PC, on a different port.
        ("sec-fetch-site", "same-site", StatusCode::FORBIDDEN),
        // Browsers that don't send Sec-Fetch-Site.
        ("origin", "https://evil.example", StatusCode::FORBIDDEN),
        ("origin", "null", StatusCode::FORBIDDEN),
    ] {
        let request = request("POST", "/accounts")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(name, value)
            .body(Body::from("name=Checking&kind=checking"))
            .unwrap();
        let (status, body) = read(send(&pool, request).await).await;
        assert_eq!(status, expected, "{name}: {value}\n{body}");
    }

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}
