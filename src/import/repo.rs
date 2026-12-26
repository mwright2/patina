use sqlx::{Sqlite, SqliteConnection};

use super::model::{ImportSummary, Statement, StatementRow};
use crate::{
    db,
    kernel::{AccountId, TransactionId},
    transactions::{
        Allocation, NewTransaction,
        repo::{self as transactions_repo, SaveError},
    },
};

/// Saves every row that hasn't been imported into this account before.
pub async fn save(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    account_id: AccountId,
    statement: &Statement,
) -> Result<ImportSummary, SaveError> {
    let mut summary = ImportSummary::default();

    for row in statement.rows() {
        if is_imported(tx, account_id, &row.key).await? {
            summary.duplicates.push(row.clone());
            continue;
        }

        let new = NewTransaction {
            account_id,
            date: row.date,
            payee: row.payee.clone(),
            allocation: Allocation::single(row.amount, None),
        };
        let id = transactions_repo::insert(tx, &new).await?;
        record(tx, account_id, row, id).await?;
        summary.imported.push(id);
    }

    Ok(summary)
}

/// True even if the imported transaction was deleted since (0012).
async fn is_imported(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    key: &str,
) -> Result<bool, db::Error> {
    let found = sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM transaction_imports WHERE account_id = ? AND import_key = ?
           ) AS "found!: bool""#,
        account_id,
        key,
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(found)
}

async fn record(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    row: &StatementRow,
    transaction_id: TransactionId,
) -> Result<(), db::Error> {
    sqlx::query!(
        "INSERT INTO transaction_imports (account_id, import_key, description, transaction_id)
         VALUES (?, ?, ?, ?)",
        account_id,
        row.key,
        row.description,
        transaction_id,
    )
    .execute(&mut *conn)
    .await?;

    Ok(())
}
