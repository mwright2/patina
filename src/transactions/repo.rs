use chrono::NaiveDate;
use sqlx::{Sqlite, SqliteConnection};

use super::model::{self, Allocation, ArchivedError, Line, NewTransaction, Transaction};
use crate::{
    accounts, categories, db,
    kernel::{AccountId, CategoryId, Money, TransactionId, YearMonth},
};

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error(transparent)]
    Archived(#[from] ArchivedError),
    #[error(transparent)]
    Db(#[from] db::Error),
}

impl From<sqlx::Error> for SaveError {
    fn from(err: sqlx::Error) -> Self {
        SaveError::Db(err.into())
    }
}

/// One row per line, with the transaction's columns repeated (0010).
struct LineRow {
    id: TransactionId,
    account_id: AccountId,
    posted_on: NaiveDate,
    payee: String,
    amount: Money,
    /// `None` when the transaction has no lines (LEFT JOIN).
    line_amount: Option<Money>,
    category_id: Option<CategoryId>,
}

/// Groups rows into transactions. Rows of one transaction must be adjacent.
fn assemble(rows: Vec<LineRow>) -> Result<Vec<Transaction>, db::Error> {
    rows.chunk_by(|a, b| a.id == b.id)
        .map(into_transaction)
        .collect()
}

fn into_transaction(rows: &[LineRow]) -> Result<Transaction, db::Error> {
    let first = &rows[0];
    let lines = rows
        .iter()
        .filter_map(|row| {
            row.line_amount.map(|amount| Line {
                amount,
                category_id: row.category_id,
            })
        })
        .collect();
    let allocation = Allocation::split(first.amount, lines)
        .map_err(|e| db::Error::Corrupt(format!("transaction {}: {e}", first.id)))?;

    Ok(Transaction {
        id: first.id,
        account_id: first.account_id,
        date: first.posted_on,
        payee: first.payee.clone(),
        allocation,
    })
}

pub async fn get(conn: &mut SqliteConnection, id: TransactionId) -> Result<Transaction, db::Error> {
    let rows = sqlx::query_as!(
        LineRow,
        r#"SELECT t.id AS "id: TransactionId", t.account_id AS "account_id: AccountId",
                  t.posted_on AS "posted_on: NaiveDate", t.payee, t.amount AS "amount: Money",
                  l.amount AS "line_amount?: Money", l.category_id AS "category_id?: CategoryId"
           FROM transactions t
           LEFT JOIN transaction_lines l ON l.transaction_id = t.id
           WHERE t.id = ?
           ORDER BY l.position"#,
        id,
    )
    .fetch_all(&mut *conn)
    .await?;

    assemble(rows)?
        .into_iter()
        .next()
        .ok_or(db::Error::NotFound)
}

/// An account's transactions, oldest first.
pub async fn list_for_account(
    conn: &mut SqliteConnection,
    account_id: AccountId,
) -> Result<Vec<Transaction>, db::Error> {
    let rows = sqlx::query_as!(
        LineRow,
        r#"SELECT t.id AS "id: TransactionId", t.account_id AS "account_id: AccountId",
                  t.posted_on AS "posted_on: NaiveDate", t.payee, t.amount AS "amount: Money",
                  l.amount AS "line_amount?: Money", l.category_id AS "category_id?: CategoryId"
           FROM transactions t
           LEFT JOIN transaction_lines l ON l.transaction_id = t.id
           WHERE t.account_id = ?
           ORDER BY t.posted_on, t.id, l.position"#,
        account_id,
    )
    .fetch_all(&mut *conn)
    .await?;

    assemble(rows)
}

/// Every transaction posted in a month, oldest first.
pub async fn list_in_month(
    conn: &mut SqliteConnection,
    month: YearMonth,
) -> Result<Vec<Transaction>, db::Error> {
    let from = month.first_day();
    let to = month.next().first_day();
    let rows = sqlx::query_as!(
        LineRow,
        r#"SELECT t.id AS "id: TransactionId", t.account_id AS "account_id: AccountId",
                  t.posted_on AS "posted_on: NaiveDate", t.payee, t.amount AS "amount: Money",
                  l.amount AS "line_amount?: Money", l.category_id AS "category_id?: CategoryId"
           FROM transactions t
           LEFT JOIN transaction_lines l ON l.transaction_id = t.id
           WHERE t.posted_on >= ? AND t.posted_on < ?
           ORDER BY t.posted_on, t.id, l.position"#,
        from,
        to,
    )
    .fetch_all(&mut *conn)
    .await?;

    assemble(rows)
}

/// Every transaction without a category, or with a part that has none, oldest
/// first.
pub async fn list_uncategorized(
    conn: &mut SqliteConnection,
) -> Result<Vec<Transaction>, db::Error> {
    // The subquery picks the transactions. The join then reads all their lines,
    // because a split transaction needs every one.
    let rows = sqlx::query_as!(
        LineRow,
        r#"SELECT t.id AS "id: TransactionId", t.account_id AS "account_id: AccountId",
                  t.posted_on AS "posted_on: NaiveDate", t.payee, t.amount AS "amount: Money",
                  l.amount AS "line_amount?: Money", l.category_id AS "category_id?: CategoryId"
           FROM transactions t
           LEFT JOIN transaction_lines l ON l.transaction_id = t.id
           WHERE t.id IN (SELECT transaction_id FROM transaction_lines WHERE category_id IS NULL)
           ORDER BY t.posted_on, t.id, l.position"#,
    )
    .fetch_all(&mut *conn)
    .await?;

    assemble(rows)
}

/// The month of the newest transaction, or `None` if there are none.
pub async fn latest_month(conn: &mut SqliteConnection) -> Result<Option<YearMonth>, db::Error> {
    let latest =
        sqlx::query_scalar!(r#"SELECT max(posted_on) AS "latest: NaiveDate" FROM transactions"#)
            .fetch_one(&mut *conn)
            .await?;

    Ok(latest.map(YearMonth::of))
}

pub async fn insert(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    new: &NewTransaction,
) -> Result<TransactionId, SaveError> {
    check_references(tx, new.account_id, &new.allocation, None).await?;

    let id = sqlx::query_scalar!(
        r#"INSERT INTO transactions (account_id, posted_on, payee, amount)
           VALUES (?, ?, ?, ?)
           RETURNING id AS "id!: TransactionId""#,
        new.account_id,
        new.date,
        new.payee,
        new.allocation.amount(),
    )
    .fetch_one(&mut **tx)
    .await?;

    insert_lines(tx, id, &new.allocation).await?;
    Ok(id)
}

/// Saves the transaction row and replaces all of its lines (0004, 0007).
pub async fn update(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    txn: &Transaction,
) -> Result<(), SaveError> {
    let stored = get(tx, txn.id).await?;
    check_references(tx, txn.account_id, &txn.allocation, Some(&stored)).await?;

    sqlx::query!(
        "UPDATE transactions SET account_id = ?, posted_on = ?, payee = ?, amount = ?
         WHERE id = ?",
        txn.account_id,
        txn.date,
        txn.payee,
        txn.allocation.amount(),
        txn.id,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "DELETE FROM transaction_lines WHERE transaction_id = ?",
        txn.id
    )
    .execute(&mut **tx)
    .await?;

    insert_lines(tx, txn.id, &txn.allocation).await?;
    Ok(())
}

/// Deletes a transaction; its lines cascade.
pub async fn delete(conn: &mut SqliteConnection, id: TransactionId) -> Result<(), db::Error> {
    let result = sqlx::query!("DELETE FROM transactions WHERE id = ?", id)
        .execute(&mut *conn)
        .await?;

    if result.rows_affected() == 0 {
        return Err(db::Error::NotFound);
    }
    Ok(())
}

/// Applies the archived rule (0011) to the account and every category.
async fn check_references(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    allocation: &Allocation,
    stored: Option<&Transaction>,
) -> Result<(), SaveError> {
    let account = accounts::repo::get(conn, account_id).await?;
    model::check_account(account_id, account.archived, stored)?;

    for id in allocation.lines().iter().filter_map(|l| l.category_id) {
        let archived = categories::repo::is_archived(conn, id).await?;
        model::check_category(id, archived, stored)?;
    }
    Ok(())
}

async fn insert_lines(
    conn: &mut SqliteConnection,
    id: TransactionId,
    allocation: &Allocation,
) -> Result<(), db::Error> {
    for (position, line) in (0_i64..).zip(allocation.lines()) {
        sqlx::query!(
            "INSERT INTO transaction_lines (transaction_id, position, amount, category_id)
             VALUES (?, ?, ?, ?)",
            id,
            position,
            line.amount,
            line.category_id,
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}
