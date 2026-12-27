mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use sqlx::SqlitePool;

/// Two accounts, one of them archived, with transactions in two months.
async fn add_transactions(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind, archived) VALUES
             (1, 'Checking', 'checking', 0),
             (2, 'Old Visa', 'credit_card', 1);
         INSERT INTO transactions (id, account_id, posted_on, payee, amount) VALUES
             (1, 1, '2026-11-30', 'GROCER', -4250),
             (2, 2, '2026-12-01', 'CAFE', -450),
             (3, 1, '2026-12-15', 'PAYROLL', 150000);
         INSERT INTO transaction_lines (transaction_id, position, amount) VALUES
             (1, 0, -4250), (2, 0, -450), (3, 0, 150000);",
    )
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test]
async fn without_transactions_it_points_to_importing(pool: SqlitePool) {
    let (status, body) = get(&pool, "/transactions").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("No transactions yet."), "{body}");
}

#[sqlx::test]
async fn opens_on_the_newest_month_with_the_newest_first(pool: SqlitePool) {
    add_transactions(&pool).await;
    let (_, body) = get(&pool, "/transactions").await;

    assert!(body.contains("<h1>December 2026</h1>"), "{body}");
    assert!(body.find("PAYROLL") < body.find("CAFE"), "{body}");
    assert!(body.contains("Dec 15"), "{body}");
    assert!(body.contains("$1,500.00"), "{body}");
    assert!(body.contains("-$4.50"), "{body}");
    // An archived account still has a name.
    assert!(body.contains("Old Visa"), "{body}");
    assert!(!body.contains("GROCER"), "{body}");
}

#[sqlx::test]
async fn shows_a_chosen_month_and_links_to_its_neighbors(pool: SqlitePool) {
    add_transactions(&pool).await;
    let (_, body) = get(&pool, "/transactions?month=2026-11").await;
    assert!(body.contains("GROCER"), "{body}");
    assert!(body.contains("month=2026-10"), "{body}");
    assert!(body.contains("month=2026-12"), "{body}");

    let (_, body) = get(&pool, "/transactions?month=2027-01").await;
    assert!(body.contains("No transactions this month."), "{body}");
}

#[sqlx::test]
async fn a_bad_month_is_not_found(pool: SqlitePool) {
    for month in ["", "2026-13", "december"] {
        let (status, _) = get(&pool, &format!("/transactions?month={month}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{month:?}");
    }
}

/// Two active categories and an archived one.
async fn add_categories(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO category_groups (id, name, kind) VALUES (1, 'Food', 'expense');
         INSERT INTO categories (id, group_id, name, archived) VALUES
             (1, 1, 'Groceries', 0), (2, 1, 'Restaurants', 0), (3, 1, 'Takeout', 1);",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Posts a category as a page that is up to date does.
async fn categorize(pool: &SqlitePool, id: i64, category: &str) -> Response<Body> {
    let seen: Option<String> = sqlx::query_scalar(
        "SELECT posted_on || ' ' || amount || ' ' || payee FROM transactions WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .unwrap();
    categorize_seen(pool, id, &seen.unwrap_or_default(), category).await
}

/// Posts a category as a page that showed the transaction as `seen` does.
async fn categorize_seen(pool: &SqlitePool, id: i64, seen: &str, category: &str) -> Response<Body> {
    let seen = seen.replace(' ', "+");
    let request = request("POST", &format!("/transactions/{id}/category"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(format!("seen={seen}&category={category}")))
        .unwrap();
    send(pool, request).await
}

/// The categories of a transaction's lines, in order.
async fn categories_of(pool: &SqlitePool, id: i64) -> Vec<Option<i64>> {
    sqlx::query_scalar(
        "SELECT category_id FROM transaction_lines WHERE transaction_id = ? ORDER BY position",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn without_categories_it_points_to_setting_them_up(pool: SqlitePool) {
    add_transactions(&pool).await;
    let (_, body) = get(&pool, "/transactions").await;
    assert!(body.contains("set up your categories"), "{body}");
    assert!(!body.contains("<select"), "{body}");
}

#[sqlx::test]
async fn categorizing_saves_and_returns_to_the_transaction(pool: SqlitePool) {
    add_transactions(&pool).await;
    add_categories(&pool).await;

    let response = categorize(&pool, 1, "2").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION],
        "/transactions?month=2026-11#transaction-1"
    );
    assert_eq!(categories_of(&pool, 1).await, [Some(2)]);
    let (_, body) = get(&pool, "/transactions?month=2026-11").await;
    assert!(
        body.contains(r#"<option value="2" selected>Restaurants"#),
        "{body}"
    );

    categorize(&pool, 1, "").await;
    assert_eq!(categories_of(&pool, 1).await, [None]);
}

#[sqlx::test]
async fn an_archived_category_is_offered_only_where_it_is_used(pool: SqlitePool) {
    add_transactions(&pool).await;
    add_categories(&pool).await;
    let (_, body) = get(&pool, "/transactions?month=2026-11").await;
    assert!(!body.contains("Takeout"), "{body}");

    // From a page that was open when the category was archived.
    let (status, body) = read(categorize(&pool, 1, "3").await).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("That category is archived."), "{body}");
    assert!(body.contains("GROCER"), "{body}");
    assert_eq!(categories_of(&pool, 1).await, [None]);

    sqlx::raw_sql("UPDATE transaction_lines SET category_id = 3 WHERE transaction_id = 1")
        .execute(&pool)
        .await
        .unwrap();
    let (_, body) = get(&pool, "/transactions?month=2026-11").await;
    assert!(
        body.contains(r#"<option value="3" selected>Takeout (archived)"#),
        "{body}"
    );
}

#[sqlx::test]
async fn a_split_transaction_keeps_its_lines(pool: SqlitePool) {
    add_transactions(&pool).await;
    add_categories(&pool).await;
    sqlx::raw_sql(
        "UPDATE transaction_lines SET amount = -4000, category_id = 1 WHERE transaction_id = 1;
         INSERT INTO transaction_lines (transaction_id, position, amount) VALUES (1, 1, -250);",
    )
    .execute(&pool)
    .await
    .unwrap();

    let (_, body) = get(&pool, "/transactions?month=2026-11").await;
    assert!(body.contains("Split"), "{body}");
    assert!(!body.contains("<select"), "{body}");

    let (status, body) = read(categorize(&pool, 1, "2").await).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("That transaction is split"), "{body}");
    assert_eq!(categories_of(&pool, 1).await, [Some(1), None]);
}

#[sqlx::test]
async fn categorizing_with_an_unknown_id_is_not_found(pool: SqlitePool) {
    add_transactions(&pool).await;
    add_categories(&pool).await;
    for (id, category) in [(999, "1"), (1, "999"), (1, "food")] {
        let response = categorize(&pool, id, category).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{id} {category}");
    }
    assert_eq!(categories_of(&pool, 1).await, [None]);
}

#[sqlx::test]
async fn can_show_one_category_or_what_has_none(pool: SqlitePool) {
    add_transactions(&pool).await;
    add_categories(&pool).await;
    // CAFE is split between Groceries and nothing.
    sqlx::raw_sql(
        "UPDATE transaction_lines SET amount = -300, category_id = 1 WHERE transaction_id = 2;
         INSERT INTO transaction_lines (transaction_id, position, amount) VALUES (2, 1, -150);",
    )
    .execute(&pool)
    .await
    .unwrap();

    let (_, body) = get(&pool, "/transactions?month=2026-12&category=1").await;
    assert!(body.contains("CAFE") && !body.contains("PAYROLL"), "{body}");
    assert!(
        body.contains("<strong>Groceries</strong>, -$3.00 in total"),
        "{body}"
    );
    assert!(body.contains("Split, part of -$4.50"), "{body}");
    assert!(body.contains("month=2026-11&amp;category=1"), "{body}");

    let (_, body) = get(&pool, "/transactions?month=2026-12&category=none").await;
    assert!(body.contains("CAFE") && body.contains("PAYROLL"), "{body}");
    assert!(body.contains("$1,498.50 in total"), "{body}");

    for category in ["999", "food", ""] {
        let uri = format!("/transactions?month=2026-12&category={category}");
        let (status, _) = get(&pool, &uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{category:?}");
    }
}

#[sqlx::test]
async fn categorizing_in_a_filtered_month_leads_back_to_it(pool: SqlitePool) {
    add_transactions(&pool).await;
    add_categories(&pool).await;
    let (_, body) = get(&pool, "/transactions?month=2026-11&category=none").await;
    assert!(body.contains(r#"name="filter" value="none""#), "{body}");

    let response = categorize(&pool, 1, "2&filter=none").await;
    assert_eq!(
        response.headers()[header::LOCATION],
        "/transactions?month=2026-11&category=none#transaction-1"
    );
    assert_eq!(categories_of(&pool, 1).await, [Some(2)]);

    // A refused choice keeps the filter too.
    let (_, body) = read(categorize(&pool, 2, "3&filter=none").await).await;
    assert!(body.contains("That category is archived."), "{body}");
    assert!(
        body.contains("Only <strong>Uncategorized</strong>"),
        "{body}"
    );

    // It ends up in an address, so nothing else is accepted.
    let response = categorize(&pool, 1, "1&filter=none%23x").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(categories_of(&pool, 1).await, [Some(2)]);
}

#[sqlx::test]
async fn an_old_page_cannot_change_the_transaction_that_got_its_id(pool: SqlitePool) {
    add_transactions(&pool).await;
    add_categories(&pool).await;
    let seen = "2026-12-15 150000 PAYROLL";
    let (_, body) = get(&pool, "/transactions?month=2026-12").await;
    assert!(
        body.contains(&format!(r#"name="seen" value="{seen}""#)),
        "{body}"
    );

    // As undoing an import and importing another file does. The same payee on
    // another day is another transaction too.
    for (date, payee) in [("2026-10-05", "GROCER"), ("2026-10-15", "PAYROLL")] {
        sqlx::raw_sql("DELETE FROM transactions WHERE id = 3")
            .execute(&pool)
            .await
            .unwrap();
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO transactions (account_id, posted_on, payee, amount)
             VALUES (1, ?, ?, 150000) RETURNING id",
        )
        .bind(date)
        .bind(payee)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(id, 3, "SQLite gave the ID to the new transaction");
        sqlx::raw_sql("INSERT INTO transaction_lines VALUES (3, 0, 150000, NULL)")
            .execute(&pool)
            .await
            .unwrap();

        let (status, body) = read(categorize_seen(&pool, 3, seen, "1").await).await;
        assert_eq!(categories_of(&pool, 3).await, [None], "{payee}");
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(body.contains("Nothing was saved"), "{body}");
        // The month that the old page showed, not the other transaction's.
        assert!(body.contains("<h1>December 2026</h1>"), "{body}");
    }
}
