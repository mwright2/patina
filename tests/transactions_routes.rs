mod common;

use axum::http::StatusCode;
use common::get;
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
