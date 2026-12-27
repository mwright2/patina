use chrono::{DateTime, Local};
use sqlx::{Sqlite, SqliteConnection};

use super::model::{Format, Import, ImportSummary, Statement, StatementRow};
use crate::{
    balances::{self, NewBalance},
    db,
    kernel::{AccountId, ImportId, Name, TransactionId},
    rules,
    transactions::{
        Allocation, NewTransaction,
        repo::{self as transactions_repo, SaveError},
    },
};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// Keys from different formats never match, so everything would be
    /// imported a second time (0016).
    #[error("the account was filled from another file format")]
    OtherFormat,
    #[error(transparent)]
    Save(#[from] SaveError),
}

impl From<db::Error> for ImportError {
    fn from(err: db::Error) -> Self {
        ImportError::Save(err.into())
    }
}

impl From<sqlx::Error> for ImportError {
    fn from(err: sqlx::Error) -> Self {
        ImportError::Save(err.into())
    }
}

struct ImportRow {
    id: ImportId,
    account: String,
    imported_at: Option<DateTime<Local>>,
    file_name: Option<String>,
    added: i64,
    remaining: i64,
}

impl ImportRow {
    fn into_import(self) -> Result<Import, db::Error> {
        let id = self.id;
        Ok(Import {
            id,
            account: Name::new(&self.account)
                .ok_or_else(|| db::Error::Corrupt(format!("import {id}: blank account name")))?,
            imported_at: self.imported_at,
            file_name: self.file_name,
            added: self.added,
            remaining: self.remaining,
        })
    }
}

/// Every import that can be undone, newest first.
pub async fn list(conn: &mut SqliteConnection) -> Result<Vec<Import>, db::Error> {
    sqlx::query_as!(
        ImportRow,
        r#"SELECT i.id AS "id!: ImportId", a.name AS "account!",
                  i.imported_at AS "imported_at?: DateTime<Local>", i.file_name AS "file_name?",
                  count(ti.import_key) AS "added!: i64",
                  count(ti.transaction_id) AS "remaining!: i64"
           FROM imports i
           JOIN accounts a ON a.id = i.account_id
           LEFT JOIN transaction_imports ti ON ti.import_id = i.id
           GROUP BY i.id
           ORDER BY i.id DESC"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(ImportRow::into_import)
    .collect()
}

pub async fn get(conn: &mut SqliteConnection, id: ImportId) -> Result<Import, db::Error> {
    sqlx::query_as!(
        ImportRow,
        r#"SELECT i.id AS "id!: ImportId", a.name AS "account!",
                  i.imported_at AS "imported_at?: DateTime<Local>", i.file_name AS "file_name?",
                  count(ti.import_key) AS "added!: i64",
                  count(ti.transaction_id) AS "remaining!: i64"
           FROM imports i
           JOIN accounts a ON a.id = i.account_id
           LEFT JOIN transaction_imports ti ON ti.import_id = i.id
           WHERE i.id = ?
           GROUP BY i.id"#,
        id,
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(db::Error::NotFound)?
    .into_import()
}

/// How many of an import's transactions were categorized, split or moved to
/// another account, which undoing it would lose.
pub async fn count_changed(conn: &mut SqliteConnection, id: ImportId) -> Result<i64, db::Error> {
    let changed = sqlx::query_scalar!(
        r#"SELECT count(*) AS "changed!: i64"
           FROM transaction_imports ti
           JOIN transactions t ON t.id = ti.transaction_id
           WHERE ti.import_id = ?
             AND (t.account_id <> ti.account_id
                  OR EXISTS (
                      SELECT 1 FROM transaction_lines l
                      WHERE l.transaction_id = t.id
                        AND (l.category_id IS NOT NULL OR l.position > 0)
                  ))"#,
        id,
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(changed)
}

/// Deletes an import with all its transactions and its balance, and forgets
/// their keys so the file can be imported again.
pub async fn undo(tx: &mut sqlx::Transaction<'_, Sqlite>, id: ImportId) -> Result<(), db::Error> {
    // Read before deleting, because deleting a transaction clears its link.
    let transaction_ids = sqlx::query_scalar!(
        r#"SELECT transaction_id AS "id!: TransactionId"
           FROM transaction_imports
           WHERE import_id = ? AND transaction_id IS NOT NULL"#,
        id,
    )
    .fetch_all(&mut **tx)
    .await?;

    for transaction_id in transaction_ids {
        transactions_repo::delete(tx, transaction_id).await?;
    }

    sqlx::query!("DELETE FROM transaction_imports WHERE import_id = ?", id)
        .execute(&mut **tx)
        .await?;

    balances::repo::delete_of_import(tx, id).await?;

    let result = sqlx::query!("DELETE FROM imports WHERE id = ?", id)
        .execute(&mut **tx)
        .await?;

    if result.rows_affected() == 0 {
        return Err(db::Error::NotFound);
    }
    Ok(())
}

/// Saves every row that hasn't been imported into this account before, and the
/// file's balance. The import is recorded only if that adds something.
pub async fn save(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    account_id: AccountId,
    statement: &Statement,
    file_name: Option<&str>,
) -> Result<ImportSummary, ImportError> {
    if has_other_format(tx, account_id, statement.format()).await? {
        return Err(ImportError::OtherFormat);
    }

    let mut new_rows = Vec::new();
    let mut summary = ImportSummary::default();
    for row in statement.rows() {
        if is_imported(tx, account_id, &row.key).await? {
            summary.duplicates.push(row.clone());
        } else {
            new_rows.push(row);
        }
    }
    let new_balance = match statement.balance() {
        Some(balance) if !balances::repo::exists(tx, account_id, balance.as_of).await? => {
            Some(NewBalance {
                account_id,
                as_of: balance.as_of,
                amount: balance.amount,
            })
        }
        _ => None,
    };
    if new_rows.is_empty() && new_balance.is_none() {
        return Ok(summary);
    }

    let import_id = insert(tx, account_id, file_name).await?;
    summary.import_id = Some(import_id);
    let rules = rules::repo::list_active(tx).await?;
    for row in new_rows {
        let category_id = rules::model::find(&rules, &row.payee).map(|rule| rule.category_id);
        if category_id.is_some() {
            summary.categorized += 1;
        }
        let new = NewTransaction {
            account_id,
            date: row.date,
            payee: row.payee.clone(),
            allocation: Allocation::single(row.amount, category_id),
        };
        let id = transactions_repo::insert(tx, &new).await?;
        record(tx, account_id, import_id, row, id).await?;
        summary.imported.push(id);
    }
    if let Some(balance) = new_balance {
        balances::repo::save(tx, &balance, Some(import_id)).await?;
        summary.saved_balance = true;
    }

    Ok(summary)
}

async fn has_other_format(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    format: Format,
) -> Result<bool, db::Error> {
    let prefix = format.key_prefix();
    let found = sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM transaction_imports
               WHERE account_id = ? AND substr(import_key, 1, length(?)) <> ?
           ) AS "found!: bool""#,
        account_id,
        prefix,
        prefix,
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(found)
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

async fn insert(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    file_name: Option<&str>,
) -> Result<ImportId, db::Error> {
    let id = sqlx::query_scalar!(
        r#"INSERT INTO imports (account_id, imported_at, file_name)
           VALUES (?, datetime('now'), ?)
           RETURNING id AS "id!: ImportId""#,
        account_id,
        file_name,
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(id)
}

async fn record(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    import_id: ImportId,
    row: &StatementRow,
    transaction_id: TransactionId,
) -> Result<(), db::Error> {
    sqlx::query!(
        "INSERT INTO transaction_imports
             (account_id, import_key, import_id, description, transaction_id)
         VALUES (?, ?, ?, ?, ?)",
        account_id,
        row.key,
        import_id,
        row.description,
        transaction_id,
    )
    .execute(&mut *conn)
    .await?;

    Ok(())
}
