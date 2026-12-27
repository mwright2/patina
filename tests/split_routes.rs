mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use sqlx::SqlitePool;

/// What a page shows of transaction 1, which has a category and isn't split.
const SEEN: &str = "seen=2026-12-01+-12000+BIG+STORE&was=-12000:1";

/// A purchase with a category, a split one with an archived category and a part
/// without one, and a deposit.
async fn seed(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (1, 'Checking', 'checking');
         INSERT INTO category_groups (id, name, kind) VALUES (1, 'Food', 'expense');
         INSERT INTO categories (id, group_id, name, archived) VALUES
             (1, 1, 'Groceries', 0), (2, 1, 'Household', 0), (3, 1, 'Takeout', 1);
         INSERT INTO transactions (id, account_id, posted_on, payee, amount) VALUES
             (1, 1, '2026-12-01', 'BIG STORE', -12000),
             (2, 1, '2026-12-02', 'CORNER STORE', -9000),
             (3, 1, '2026-12-03', 'PAYROLL', 150000);
         INSERT INTO transaction_lines (transaction_id, position, amount, category_id) VALUES
             (1, 0, -12000, 1), (2, 0, -6000, 3), (2, 1, -3000, NULL), (3, 0, 150000, NULL);",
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

/// Posts a form that should be saved, and returns where it leads.
async fn save(pool: &SqlitePool, uri: &str, form: &str) -> String {
    let response = post(pool, uri, form).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}: {form}");
    let location = response.headers()[header::LOCATION].to_str().unwrap();
    location.to_owned()
}

/// Posts a form that should be refused, and returns the page.
async fn refused(pool: &SqlitePool, uri: &str, form: &str) -> String {
    let (status, body) = read(post(pool, uri, form).await).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
    assert!(body.contains("Nothing was saved"), "{body}");
    body
}

/// The amount and category of a transaction's lines, in order.
async fn lines(pool: &SqlitePool, id: i64) -> Vec<(i64, Option<i64>)> {
    sqlx::query_as(
        "SELECT amount, category_id FROM transaction_lines
         WHERE transaction_id = ? ORDER BY position",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn a_new_split_starts_with_the_category_it_has(pool: SqlitePool) {
    seed(&pool).await;
    let (status, body) = get(&pool, "/transactions/1/split").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<strong>$120.00</strong> spent"), "{body}");
    assert_eq!(body.matches("<select").count(), 4, "{body}");
    assert_eq!(body.matches(r#"<option value="1" selected>"#).count(), 1);
    assert_eq!(body.matches(" selected>").count(), 1, "{body}");
    assert!(!body.contains("Takeout"), "{body}");

    let (_, body) = get(&pool, "/transactions/3/split").await;
    assert!(
        body.contains("<strong>$1,500.00</strong> received"),
        "{body}"
    );
}

#[sqlx::test]
async fn saves_a_split_and_shows_its_parts(pool: SqlitePool) {
    seed(&pool).await;
    // The first part keeps its blank amount and gets the rest.
    let form = format!(
        "{SEEN}&category-0=1&amount-0=&category-1=2&amount-1=$40&category-2=&amount-2=5.50\
         &category-3=&amount-3=&then=save"
    );
    let address = save(&pool, "/transactions/1/split", &form).await;
    assert_eq!(address, "/transactions?month=2026-12#transaction-1");
    assert_eq!(
        lines(&pool, 1).await,
        [(-7_450, Some(1)), (-4_000, Some(2)), (-550, None)]
    );

    let (_, body) = get(&pool, &address).await;
    let parts = "Groceries -$74.50, Household -$40.00, Uncategorized -$5.50";
    assert!(body.contains(parts), "{body}");

    // Editing shows the amounts, with room for one more.
    let (_, body) = get(&pool, "/transactions/1/split").await;
    for amount in ["$74.50", "$40.00", "$5.50"] {
        assert!(body.contains(&format!(r#"value="{amount}""#)), "{body}");
    }
    assert_eq!(body.matches("<select").count(), 4, "{body}");
}

#[sqlx::test]
async fn one_remaining_part_undoes_the_split(pool: SqlitePool) {
    seed(&pool).await;
    let form = "seen=2026-12-02+-9000+CORNER+STORE&was=-6000:3+-3000:\
                &category-0=2&amount-0=&category-1=&amount-1=";
    save(&pool, "/transactions/2/split", form).await;
    assert_eq!(lines(&pool, 2).await, [(-9_000, Some(2))]);
}

#[sqlx::test]
async fn an_archived_category_stays_only_where_it_was_used(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/transactions/2/split").await;
    assert_eq!(body.matches("Takeout (archived)").count(), 1, "{body}");
    let form = "seen=2026-12-02+-9000+CORNER+STORE&was=-6000:3+-3000:\
                &category-0=3&amount-0=60&category-1=1&amount-1=30";
    save(&pool, "/transactions/2/split", form).await;
    assert_eq!(
        lines(&pool, 2).await,
        [(-6_000, Some(3)), (-3_000, Some(1))]
    );

    let form = format!("{SEEN}&category-0=1&amount-0=&category-1=3&amount-1=40");
    let body = refused(&pool, "/transactions/1/split", &form).await;
    assert!(body.contains("has been archived"), "{body}");
    assert!(body.contains(r#"value="40""#), "{body}");
    assert_eq!(lines(&pool, 1).await, [(-12_000, Some(1))]);
}

#[sqlx::test]
async fn mistakes_are_explained_and_kept(pool: SqlitePool) {
    seed(&pool).await;
    for (first, second, expected) in [
        ("80", "36.50", "The parts are $3.50 short"),
        ("80", "41", "The parts are $1.00 more"),
        ("", "", "Only one part can have a blank amount."),
        ("", "120", "There is nothing left"),
        ("80", "0", "be zero."),
        ("80", "forty", "Enter an amount"),
        ("80", "1000000000.01", "too large"),
    ] {
        let form = format!("{SEEN}&category-0=1&amount-0={first}&category-1=2&amount-1={second}");
        let body = refused(&pool, "/transactions/1/split", &form).await;
        assert!(body.contains(expected), "{first} {second}: {body}");
        assert!(body.contains(&format!(r#"value="{second}""#)), "{body}");
        assert!(body.contains(r#"<option value="2" selected>"#), "{body}");
    }
    refused(
        &pool,
        "/transactions/1/split",
        &format!("{SEEN}&amount-0=&category-0="),
    )
    .await;
    assert_eq!(lines(&pool, 1).await, [(-12_000, Some(1))]);
}

#[sqlx::test]
async fn more_parts_can_be_added_without_losing_what_was_typed(pool: SqlitePool) {
    seed(&pool).await;
    let form = format!("{SEEN}&category-0=2&amount-0=12&then=more");
    let response = post(&pool, "/transactions/1/split?category=1", &form).await;
    let (status, body) = read(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.matches("<select").count(), 5, "{body}");
    assert!(body.contains(r#"value="12""#), "{body}");
    assert!(
        body.contains(r#"action="/transactions/1/split?category=1""#),
        "{body}"
    );
    assert_eq!(lines(&pool, 1).await, [(-12_000, Some(1))]);
}

#[sqlx::test]
async fn an_old_page_changes_nothing(pool: SqlitePool) {
    seed(&pool).await;
    let parts = "&category-0=1&amount-0=&category-1=2&amount-1=40";
    for old in [
        // Its category has been changed since.
        "seen=2026-12-01+-12000+BIG+STORE&was=-12000:2",
        // Another transaction got its ID.
        "seen=2026-11-01+-12000+BIG+STORE&was=-12000:1",
        "",
    ] {
        let form = format!("{old}{parts}");
        let body = refused(&pool, "/transactions/1/split", &form).await;
        assert!(body.contains("has changed since"), "{body}");
        // It shows what is saved, not what was typed.
        assert!(!body.contains(r#"value="40""#), "{body}");
    }
    assert_eq!(lines(&pool, 1).await, [(-12_000, Some(1))]);
}

#[sqlx::test]
async fn leads_back_to_where_it_was_opened(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/transactions?month=2026-12&category=1").await;
    let link = "/transactions/1/split?category=1";
    assert!(body.contains(&format!(r#"href="{link}""#)), "{body}");

    let form = format!("{SEEN}&category-0=1&amount-0=");
    for (query, expected) in [
        (
            "?category=none",
            "/transactions?month=2026-12&category=none#transaction-1",
        ),
        ("?uncategorized=50", "/uncategorized?skip=50"),
        ("?uncategorized=0&payee=3", "/uncategorized/3?skip=0"),
    ] {
        let uri = format!("/transactions/1/split{query}");
        assert_eq!(save(&pool, &uri, &form).await, expected);
        let (_, body) = get(&pool, &uri).await;
        let cancel = expected.replace('&', "&#38;");
        assert!(
            body.contains(&format!(r#"href="{cancel}">Cancel"#)),
            "{body}"
        );
    }
}

#[sqlx::test]
async fn the_uncategorized_page_leads_to_splitting(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/uncategorized").await;
    assert!(body.contains(r#"value="split-3""#), "{body}");
    let edit = r#"href="/transactions/2/split?uncategorized=0""#;
    assert!(body.contains(edit), "{body}");

    // What was chosen is saved on the way.
    let form = "seen-3=PAYROLL&category-3=1&then=split-3";
    let address = save(&pool, "/uncategorized", form).await;
    assert_eq!(address, "/transactions/3/split?uncategorized=0");
    assert_eq!(lines(&pool, 3).await, [(150_000, Some(1))]);

    let address = save(&pool, "/uncategorized/3?skip=0", "then=split-3").await;
    assert_eq!(address, "/transactions/3/split?uncategorized=0&payee=3");
}

#[sqlx::test]
async fn bad_requests_are_not_found(pool: SqlitePool) {
    seed(&pool).await;
    for uri in [
        "/transactions/999/split",
        "/transactions/1/split?category=none%23x",
    ] {
        let (status, _) = get(&pool, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        let response = post(&pool, uri, &format!("{SEEN}&amount-0=")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    for category in ["999", "food"] {
        let form = format!("{SEEN}&category-0={category}&amount-0=");
        let response = post(&pool, "/transactions/1/split", &form).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{category}");
    }
}
