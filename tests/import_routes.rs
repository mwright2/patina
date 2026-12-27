mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use patina::{
    accounts::{self, AccountKind, NewAccount},
    kernel::{AccountId, Name},
};
use sqlx::SqlitePool;

const FILE: &str = include_str!("fixtures/BANK_NAME.csv");
const QFX: &str = include_str!("fixtures/BANK_NAME.qfx");

async fn add_account(pool: &SqlitePool) -> AccountId {
    let new = NewAccount {
        name: Name::new("Joint Checking").unwrap(),
        kind: AccountKind::Checking,
    };
    let mut conn = pool.acquire().await.unwrap();
    accounts::repo::insert(&mut conn, &new).await.unwrap()
}

/// Posts a file the way a browser does.
async fn upload(pool: &SqlitePool, id: AccountId, file: &str) -> (StatusCode, String) {
    let body = format!(
        "--XX\r\n\
         Content-Disposition: form-data; name=\"file\"; filename=\"export.csv\"\r\n\
         Content-Type: text/csv\r\n\r\n\
         {file}\r\n--XX--\r\n"
    );
    let request = request("POST", &format!("/accounts/{id}/import"))
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=XX")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(body))
        .unwrap();
    read(send(pool, request).await).await
}

async fn undo(pool: &SqlitePool, uri: &str) -> Response<Body> {
    let request = request("POST", uri)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    send(pool, request).await
}

async fn count(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM transactions")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn form_names_the_account(pool: SqlitePool) {
    let id = add_account(&pool).await;
    let (status, body) = get(&pool, &format!("/accounts/{id}/import")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Import into Joint Checking"), "{body}");
}

#[sqlx::test]
async fn missing_account_is_not_found(pool: SqlitePool) {
    let (status, _) = get(&pool, "/accounts/999/import").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = upload(&pool, AccountId::new(999), FILE).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn imports_a_file_and_links_to_its_newest_month(pool: SqlitePool) {
    let id = add_account(&pool).await;
    let (status, body) = upload(&pool, id, FILE).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("New transactions: 5"), "{body}");
    assert!(!body.contains("Skipped"), "{body}");
    assert!(body.contains("/transactions?month=2026-12"), "{body}");
    assert_eq!(count(&pool).await, 5);
}

#[sqlx::test]
async fn importing_again_lists_what_was_skipped(pool: SqlitePool) {
    let id = add_account(&pool).await;
    upload(&pool, id, FILE).await;
    let (status, body) = upload(&pool, id, FILE).await;

    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("New transactions: 0"), "{body}");
    assert!(body.contains("imported before: 5"), "{body}");
    assert!(body.contains("ACME PAYROLL"), "{body}");
    assert_eq!(count(&pool).await, 5);
}

#[sqlx::test]
async fn a_bad_row_rejects_the_file_and_is_listed(pool: SqlitePool) {
    let id = add_account(&pool).await;
    let bad = FILE.replace("12/02/2026", "12/02/26");
    let (status, body) = upload(&pool, id, &bad).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("some rows could not be read"), "{body}");
    assert!(body.contains("line 6: invalid date"), "{body}");
    assert_eq!(count(&pool).await, 0);
}

#[sqlx::test]
async fn a_long_list_of_bad_rows_is_cut_short(pool: SqlitePool) {
    let id = add_account(&pool).await;
    let header = FILE.lines().next().unwrap();
    let file = format!("{header}\n{}", "x\n".repeat(25));
    let (_, body) = upload(&pool, id, &file).await;

    assert_eq!(body.matches("<li>").count(), 20, "{body}");
    assert!(body.contains("And 5 more."), "{body}");
}

#[sqlx::test]
async fn unusable_files_say_why(pool: SqlitePool) {
    let id = add_account(&pool).await;
    let too_large = "x".repeat(3 * 1024 * 1024);
    for (file, expected) in [
        ("", "no file was chosen"),
        ("Date,Amount\n", "the file has no"),
        (too_large.as_str(), "larger than 2 MB"),
    ] {
        let (status, body) = upload(&pool, id, file).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{expected}");
        assert!(body.contains(expected), "{expected}: {body}");
    }
}

#[sqlx::test]
async fn archived_account_is_refused(pool: SqlitePool) {
    let id = add_account(&pool).await;
    sqlx::raw_sql("UPDATE accounts SET archived = 1")
        .execute(&pool)
        .await
        .unwrap();

    let (status, body) = upload(&pool, id, FILE).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("this account is archived"), "{body}");
    assert_eq!(count(&pool).await, 0);
}

#[sqlx::test]
async fn an_account_filled_from_qfx_refuses_csv(pool: SqlitePool) {
    let id = add_account(&pool).await;
    let (status, body) = upload(&pool, id, QFX).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("New transactions: 5"), "{body}");

    let (status, body) = upload(&pool, id, FILE).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("another type of file"), "{body}");
    assert_eq!(count(&pool).await, 5);
}

#[sqlx::test]
async fn an_empty_import_list_says_so(pool: SqlitePool) {
    let (status, body) = get(&pool, "/imports").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("No imports yet"), "{body}");
}

#[sqlx::test]
async fn an_import_is_listed_and_can_be_undone(pool: SqlitePool) {
    let id = add_account(&pool).await;
    let (_, body) = upload(&pool, id, FILE).await;
    assert!(body.contains(r#"href="/imports/1/undo""#), "{body}");

    let (_, body) = get(&pool, "/imports").await;
    assert!(body.contains("<td>export.csv</td>"), "{body}");
    assert!(body.contains("<td>Joint Checking</td>"), "{body}");
    assert!(body.contains(r#"<td class="amount">5</td>"#), "{body}");
    assert!(body.contains(r#"href="/imports/1/undo""#), "{body}");

    // Asking changes nothing.
    let (status, body) = get(&pool, "/imports/1/undo").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("will be deleted: 5"), "{body}");
    assert_eq!(count(&pool).await, 5);

    let response = undo(&pool, "/imports/1/undo").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/imports");
    assert_eq!(count(&pool).await, 0);

    // A second click finds nothing to undo.
    let (status, _) = read(undo(&pool, "/imports/1/undo").await).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get(&pool, "/imports/1/undo").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn the_undo_page_mentions_lost_work_only_if_there_is_any(pool: SqlitePool) {
    let id = add_account(&pool).await;
    upload(&pool, id, FILE).await;
    let (_, body) = get(&pool, "/imports/1/undo").await;
    assert!(!body.contains("Of those"), "{body}");
    assert!(!body.contains("Already deleted"), "{body}");

    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (50, 'Other', 'cash');
         UPDATE transactions SET account_id = 50 WHERE payee = 'CORNER CAFE';
         DELETE FROM transactions WHERE payee = 'CHECK';",
    )
    .execute(&pool)
    .await
    .unwrap();

    let (_, body) = get(&pool, "/imports/1/undo").await;
    assert!(body.contains("will be deleted: 4"), "{body}");
    assert!(body.contains("another account: 2"), "{body}");
    assert!(body.contains("if imported again: 1"), "{body}");
}

#[sqlx::test]
async fn an_import_that_adds_nothing_offers_no_undo(pool: SqlitePool) {
    let id = add_account(&pool).await;
    upload(&pool, id, FILE).await;
    let (_, body) = upload(&pool, id, FILE).await;
    assert!(!body.contains("/undo"), "{body}");
}

#[sqlx::test]
async fn the_result_says_how_many_the_rules_categorized(pool: SqlitePool) {
    let id = add_account(&pool).await;
    sqlx::raw_sql(
        "INSERT INTO category_groups (id, name, kind) VALUES (1, 'Food', 'expense');
         INSERT INTO categories (id, group_id, name) VALUES (1, 1, 'Coffee Shops');
         INSERT INTO category_rules (pattern, category_id) VALUES ('cafe', 1);",
    )
    .execute(&pool)
    .await
    .unwrap();

    let (_, body) = upload(&pool, id, FILE).await;
    assert!(body.contains("Categorized by your rules: 2"), "{body}");
    assert!(body.contains("Without a category: 3"), "{body}");
    assert!(
        body.contains(r#"<a href="/uncategorized">Categorize"#),
        "{body}"
    );

    // Nothing is added the second time.
    let (_, body) = upload(&pool, id, FILE).await;
    assert!(!body.contains("Categorized by your rules"), "{body}");
    assert!(!body.contains("Without a category"), "{body}");
}
