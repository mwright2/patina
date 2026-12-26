mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use sqlx::SqlitePool;

async fn post(pool: &SqlitePool, form: &str) -> Response<Body> {
    let request = request("POST", "/accounts")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(form.to_owned()))
        .unwrap();
    send(pool, request).await
}

#[sqlx::test]
async fn empty_list_invites_the_first_account(pool: SqlitePool) {
    let (status, body) = get(&pool, "/accounts").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("No accounts yet"), "{body}");
}

#[sqlx::test]
async fn adding_an_account_redirects_and_lists_it(pool: SqlitePool) {
    let response = post(&pool, "name=+Rewards+Visa+&kind=credit_card").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/accounts");

    let (_, body) = get(&pool, "/accounts").await;
    assert!(
        body.contains("<td>Rewards Visa</td><td>Credit card</td>"),
        "{body}"
    );
}

#[sqlx::test]
async fn archived_accounts_are_not_listed(pool: SqlitePool) {
    post(&pool, "name=Old&kind=cash").await;
    sqlx::raw_sql("UPDATE accounts SET archived = 1")
        .execute(&pool)
        .await
        .unwrap();

    let (_, body) = get(&pool, "/accounts").await;
    assert!(!body.contains("<td>Old</td>"), "{body}");
}

#[sqlx::test]
async fn every_bad_field_is_reported(pool: SqlitePool) {
    for form in ["name=++&kind=loan", ""] {
        let (status, body) = read(post(&pool, form).await).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{form:?}");
        assert!(body.contains("Enter a name."), "{form:?}: {body}");
        assert!(body.contains("Choose a kind."), "{form:?}: {body}");
    }
}

#[sqlx::test]
async fn a_taken_name_keeps_what_was_typed(pool: SqlitePool) {
    post(&pool, "name=Visa&kind=credit_card").await;

    let (status, body) = read(post(&pool, "name=VISA&kind=savings").await).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body.contains("Another account already has this name."),
        "{body}"
    );
    assert!(body.contains(r#"value="VISA""#), "{body}");
    assert!(
        body.contains(r#"<option value="savings" selected>"#),
        "{body}"
    );
}

#[sqlx::test]
async fn names_are_escaped(pool: SqlitePool) {
    post(&pool, "name=%3Cscript%3Ealert(1)%3C/script%3E&kind=cash").await;

    let (_, body) = get(&pool, "/accounts").await;
    assert!(!body.contains("<script>alert"), "{body}");
    assert!(body.contains("alert(1)"), "{body}");
}
