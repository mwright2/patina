mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use sqlx::SqlitePool;

/// Two expense groups, an income group and two categories.
async fn add_categories(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO category_groups (id, name, kind) VALUES
             (1, 'Food', 'expense'), (2, 'Fun', 'expense'), (3, 'Income', 'income');
         INSERT INTO categories (id, group_id, name) VALUES
             (1, 1, 'Groceries'), (2, 1, 'Restaurants');",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn post(pool: &SqlitePool, uri: &str, form: &str) -> Response<Body> {
    let request = request("POST", uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(form.to_owned()))
        .unwrap();
    send(pool, request).await
}

/// Posts a form that should be accepted.
async fn save(pool: &SqlitePool, uri: &str, form: &str) {
    let response = post(pool, uri, form).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}: {form}");
    assert_eq!(response.headers()[header::LOCATION], "/categories");
}

/// Posts a form that should be refused, and returns the page.
async fn refused(pool: &SqlitePool, uri: &str, form: &str) -> String {
    let (status, body) = read(post(pool, uri, form).await).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {form}");
    body
}

#[sqlx::test]
async fn the_starter_set_is_offered_until_there_are_groups(pool: SqlitePool) {
    let (_, body) = get(&pool, "/categories").await;
    assert!(body.contains("Add the starter set"), "{body}");
    assert!(!body.contains("Add a category"), "{body}");

    save(&pool, "/categories/starter", "").await;

    let (_, body) = get(&pool, "/categories").await;
    assert!(body.contains("Groceries"), "{body}");
    assert!(body.contains("Add a category"), "{body}");
    assert!(!body.contains("Add the starter set"), "{body}");
}

#[sqlx::test]
async fn adds_a_group_and_a_category(pool: SqlitePool) {
    save(&pool, "/category-groups", "name=Food&kind=expense").await;
    save(&pool, "/categories", "name=+Groceries+&group=1").await;

    let (_, body) = get(&pool, "/categories").await;
    assert!(
        body.contains(r#"<a href="/category-groups/1">Food</a>"#),
        "{body}"
    );
    assert!(
        body.contains(r#"<a href="/categories/1">Groceries</a>"#),
        "{body}"
    );
}

#[sqlx::test]
async fn bad_fields_are_reported_on_their_own_form(pool: SqlitePool) {
    add_categories(&pool).await;

    let body = refused(&pool, "/categories", "name=+&group=").await;
    assert!(body.contains(r#"id="category-name-error""#), "{body}");
    assert!(body.contains(r#"id="category-group-error""#), "{body}");
    assert!(!body.contains(r#"id="group-name-error""#), "{body}");

    let body = refused(&pool, "/category-groups", "name=&kind=loan").await;
    assert!(body.contains(r#"id="group-name-error""#), "{body}");
    assert!(body.contains(r#"id="group-kind-error""#), "{body}");
    assert!(!body.contains(r#"id="category-name-error""#), "{body}");
}

#[sqlx::test]
async fn a_taken_name_keeps_what_was_typed(pool: SqlitePool) {
    add_categories(&pool).await;

    let body = refused(&pool, "/categories", "name=GROCERIES&group=2").await;
    assert!(body.contains("Another category already has"), "{body}");
    assert!(body.contains(r#"value="GROCERIES""#), "{body}");
    assert!(body.contains(r#"<option value="2" selected>"#), "{body}");

    let body = refused(&pool, "/category-groups", "name=food&kind=income").await;
    assert!(body.contains("Another group already has"), "{body}");

    let body = refused(&pool, "/categories/1", "name=restaurants&group=1").await;
    assert!(body.contains("Another category already has"), "{body}");

    let body = refused(&pool, "/category-groups/1", "name=fun").await;
    assert!(body.contains("Another group already has"), "{body}");
}

#[sqlx::test]
async fn a_category_is_renamed_and_moved_within_its_kind(pool: SqlitePool) {
    add_categories(&pool).await;
    let (_, body) = get(&pool, "/categories/2").await;
    assert!(body.contains(r#"<option value="1" selected>"#), "{body}");
    assert!(body.contains(r#"<option value="2">"#), "{body}");
    assert!(!body.contains(r#"<option value="3">"#), "{body}");

    save(&pool, "/categories/2", "name=Eating+Out&group=2").await;
    let (_, body) = get(&pool, "/categories/2").await;
    assert!(body.contains("Edit Eating Out"), "{body}");
    assert!(body.contains(r#"<option value="2" selected>"#), "{body}");

    let body = refused(&pool, "/categories/2", "name=Eating+Out&group=3").await;
    assert!(body.contains("group of the same kind"), "{body}");
}

#[sqlx::test]
async fn archiving_can_be_reversed(pool: SqlitePool) {
    add_categories(&pool).await;
    let (_, body) = get(&pool, "/categories").await;
    assert!(!body.contains("<summary>Archived"), "{body}");

    save(
        &pool,
        "/categories/2",
        "name=Restaurants&group=1&archived=on",
    )
    .await;
    save(&pool, "/category-groups/2", "name=Fun&archived=on").await;
    let (_, body) = get(&pool, "/categories").await;
    let (active, archived) = body.split_once("<summary>Archived").unwrap();
    assert!(active.contains("Groceries"), "{body}");
    assert!(!active.contains("Restaurants") && !active.contains("Fun"));
    assert!(archived.contains("Restaurants") && archived.contains("Fun"));
    for uri in ["/categories/2", "/category-groups/2"] {
        let (_, body) = get(&pool, uri).await;
        assert!(body.contains(r#"name="archived" checked"#), "{uri}: {body}");
    }

    save(&pool, "/categories/2", "name=Restaurants&group=1").await;
    save(&pool, "/category-groups/2", "name=Fun").await;
    let (_, body) = get(&pool, "/categories").await;
    assert!(!body.contains("<summary>Archived"), "{body}");
}

#[sqlx::test]
async fn missing_categories_and_groups_are_not_found(pool: SqlitePool) {
    for uri in ["/categories/999", "/category-groups/999"] {
        let (status, _) = get(&pool, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        let response = post(&pool, uri, "name=X&group=1").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
}
