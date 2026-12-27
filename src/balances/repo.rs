use std::collections::HashMap;

use chrono::{NaiveDate, NaiveDateTime};
use sqlx::SqliteConnection;

use super::model::{Balance, Day, Ledger, NewBalance};
use crate::{
    accounts, db,
    kernel::{AccountId, BalanceId, ImportId, Money},
    transactions::{model::check_account, repo::SaveError},
};

/// Every account that has a balance, with the transactions since its oldest one.
/// Two queries, so call it in a transaction (0008).
pub async fn load(conn: &mut SqliteConnection) -> Result<HashMap<AccountId, Ledger>, db::Error> {
    let mut ledgers: HashMap<AccountId, Ledger> = HashMap::new();

    let balances = sqlx::query!(
        r#"SELECT id AS "id: BalanceId", account_id AS "account_id: AccountId",
                  as_of AS "as_of: NaiveDateTime", amount AS "amount: Money",
                  day_total AS "day_total: Money", import_id AS "import_id: ImportId"
           FROM account_balances
           ORDER BY as_of"#,
    )
    .fetch_all(&mut *conn)
    .await?;
    for row in balances {
        let ledger = ledgers.entry(row.account_id).or_default();
        ledger.balances.push(Balance {
            id: row.id,
            as_of: row.as_of,
            amount: row.amount,
            day_total: row.day_total,
            import_id: row.import_id,
        });
    }

    let days = sqlx::query!(
        r#"SELECT t.account_id AS "account_id: AccountId", t.posted_on AS "date: NaiveDate",
                  sum(t.amount) AS "total!: Money", count(*) AS "count!: i64"
           FROM transactions t
           WHERE t.posted_on >= (
               SELECT date(min(b.as_of)) FROM account_balances b WHERE b.account_id = t.account_id
           )
           GROUP BY t.account_id, t.posted_on"#,
    )
    .fetch_all(&mut *conn)
    .await?;
    for row in days {
        let day = Day {
            total: row.total,
            count: row.count,
        };
        let ledger = ledgers.entry(row.account_id).or_default();
        ledger.days.insert(row.date, day);
    }

    Ok(ledgers)
}

/// Whether the account has a balance for exactly this moment.
pub async fn exists(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    as_of: NaiveDateTime,
) -> Result<bool, db::Error> {
    let found = sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM account_balances WHERE account_id = ? AND as_of = ?
           ) AS "found!: bool""#,
        account_id,
        as_of,
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(found)
}

/// Saves a balance, in place of one for the same moment. For a bank file, save
/// its transactions first.
pub async fn save(
    conn: &mut SqliteConnection,
    new: &NewBalance,
    import_id: Option<ImportId>,
) -> Result<(), SaveError> {
    let account = accounts::repo::get(conn, new.account_id).await?;
    check_account(account.id, account.archived, None)?;

    sqlx::query!(
        "INSERT INTO account_balances (account_id, as_of, amount, day_total, import_id)
         VALUES (?1, ?2, ?3,
                 (SELECT coalesce(sum(amount), 0) FROM transactions
                  WHERE account_id = ?1 AND posted_on = date(?2)),
                 ?4)
         ON CONFLICT (account_id, as_of) DO UPDATE
         SET amount = excluded.amount, day_total = excluded.day_total,
             import_id = excluded.import_id",
        new.account_id,
        new.as_of,
        new.amount,
        import_id,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The balance that an import saved, if any.
pub async fn of_import(
    conn: &mut SqliteConnection,
    import_id: ImportId,
) -> Result<Option<(NaiveDateTime, Money)>, db::Error> {
    let found = sqlx::query!(
        r#"SELECT as_of AS "as_of: NaiveDateTime", amount AS "amount: Money"
           FROM account_balances
           WHERE import_id = ?"#,
        import_id,
    )
    .fetch_optional(&mut *conn)
    .await?;

    Ok(found.map(|row| (row.as_of, row.amount)))
}

/// Deletes the balance that an import saved, if any.
pub async fn delete_of_import(
    conn: &mut SqliteConnection,
    import_id: ImportId,
) -> Result<(), db::Error> {
    sqlx::query!(
        "DELETE FROM account_balances WHERE import_id = ?",
        import_id
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Deletes a typed balance. One from a bank file goes with its import.
pub async fn delete_typed(
    conn: &mut SqliteConnection,
    account_id: AccountId,
    id: BalanceId,
) -> Result<(), db::Error> {
    let result = sqlx::query!(
        "DELETE FROM account_balances WHERE id = ? AND account_id = ? AND import_id IS NULL",
        id,
        account_id,
    )
    .execute(&mut *conn)
    .await?;

    if result.rows_affected() == 0 {
        return Err(db::Error::NotFound);
    }
    Ok(())
}
