//! Migrations that have to carry real data over. Each test stops at the old
//! version, adds rows the way the app of that time did, and finishes.

mod common;

use axum::http::StatusCode;
use common::get;
use patina::{
    db,
    import::{file, repo},
    kernel::{AccountId, ImportId},
};
use sqlx::SqlitePool;

const QFX: &str = include_str!("fixtures/BANK_NAME.qfx");

/// Every import record, without the column that 0003 adds.
async fn import_records(pool: &SqlitePool) -> Vec<(i64, String, String, Option<i64>)> {
    sqlx::query_as(
        "SELECT account_id, import_key, description, transaction_id
         FROM transaction_imports
         ORDER BY account_id, import_key",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn imports_made_before_0003_are_kept_and_can_be_undone(pool: SqlitePool) {
    let migrator = sqlx::migrate!();
    migrator.run_to(2, &pool).await.unwrap();

    // The same file in two accounts, and an account that imported nothing.
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES
             (3, 'Checking', 'checking'), (4, 'Savings', 'savings'), (5, 'Wallet', 'cash')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let statement = file::parse(QFX.as_bytes()).unwrap();
    for account_id in [3, 4] {
        for row in statement.rows() {
            let id: i64 = sqlx::query_scalar(
                "INSERT INTO transactions (account_id, posted_on, payee, amount)
                 VALUES (?, ?, ?, ?) RETURNING id",
            )
            .bind(account_id)
            .bind(row.date)
            .bind(&row.payee)
            .bind(row.amount)
            .fetch_one(&pool)
            .await
            .unwrap();
            sqlx::query("INSERT INTO transaction_lines VALUES (?, 0, ?, NULL)")
                .bind(id)
                .bind(row.amount)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO transaction_imports VALUES (?, ?, ?, ?)")
                .bind(account_id)
                .bind(&row.key)
                .bind(&row.description)
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
    }
    // One deleted since, which must still be remembered.
    sqlx::raw_sql("DELETE FROM transactions WHERE account_id = 3 AND payee = 'CHECK'")
        .execute(&pool)
        .await
        .unwrap();
    let before = import_records(&pool).await;
    assert_eq!(before.len(), 10);

    migrator.run(&pool).await.unwrap();

    assert_eq!(import_records(&pool).await, before);
    let broken = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(broken.is_empty());

    // Each account that had imported something has one import.
    let mut tx = db::begin_write(&pool).await.unwrap();
    let imports = repo::list(&mut tx).await.unwrap();
    let found: Vec<(&str, i64, i64)> = imports
        .iter()
        .map(|i| (i.account.as_str(), i.added, i.remaining))
        .collect();
    assert_eq!(found, [("Savings", 5, 5), ("Checking", 5, 4)]);
    assert!(imports.iter().all(|i| i.imported_at.is_none()));

    // Importing the file again still skips everything.
    let checking = AccountId::new(3);
    let summary = repo::save(&mut tx, checking, &statement, None)
        .await
        .unwrap();
    assert!(summary.imported.is_empty());
    tx.commit().await.unwrap();

    let checking_import: ImportId = imports[1].id;
    let (status, body) = get(&pool, &format!("/imports/{checking_import}/undo")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("can only be undone together"), "{body}");

    // Undoing one account's import leaves the other account alone.
    let mut tx = db::begin_write(&pool).await.unwrap();
    repo::undo(&mut tx, checking_import).await.unwrap();
    tx.commit().await.unwrap();
    let left = import_records(&pool).await;
    assert_eq!(left, before[5..]);
}

#[sqlx::test(migrations = false)]
async fn a_file_imported_before_0006_can_still_add_its_balance(pool: SqlitePool) {
    let migrator = sqlx::migrate!();
    migrator.run_to(5, &pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (3, 'Checking', 'checking');
         INSERT INTO imports (id, account_id, imported_at, file_name)
             VALUES (7, 3, '2026-12-26 18:00:00', 'export.qfx');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let statement = file::parse(QFX.as_bytes()).unwrap();
    for row in statement.rows() {
        sqlx::query("INSERT INTO transaction_imports VALUES (3, ?, 7, ?, NULL)")
            .bind(&row.key)
            .bind(&row.description)
            .execute(&pool)
            .await
            .unwrap();
    }
    let before = import_records(&pool).await;

    migrator.run(&pool).await.unwrap();

    assert_eq!(import_records(&pool).await, before);
    let mut tx = db::begin_write(&pool).await.unwrap();
    let summary = repo::save(&mut tx, AccountId::new(3), &statement, None)
        .await
        .unwrap();
    assert!(summary.imported.is_empty() && summary.saved_balance);
    assert_eq!(summary.duplicates.len(), 5);
}
