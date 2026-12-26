use sqlx::SqliteConnection;

use super::model::{Account, NewAccount};
use crate::{
    db,
    kernel::{AccountId, Name},
};

struct AccountRow {
    id: AccountId,
    name: String,
    kind: String,
    archived: bool,
}

impl AccountRow {
    fn into_account(self) -> Result<Account, db::Error> {
        let id = self.id;
        let corrupt = |what: &str| db::Error::Corrupt(format!("account {id}: {what}"));

        Ok(Account {
            id,
            name: Name::new(&self.name).ok_or_else(|| corrupt("blank name"))?,
            kind: self.kind.parse().map_err(|_| corrupt("unknown kind"))?,
            archived: self.archived,
        })
    }
}

pub async fn get(conn: &mut SqliteConnection, id: AccountId) -> Result<Account, db::Error> {
    sqlx::query_as!(
        AccountRow,
        r#"SELECT id AS "id: AccountId", name, kind, archived AS "archived: bool"
           FROM accounts
           WHERE id = ?"#,
        id.get(),
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(db::Error::NotFound)?
    .into_account()
}

pub async fn insert(conn: &mut SqliteConnection, new: &NewAccount) -> Result<AccountId, db::Error> {
    let id = sqlx::query_scalar!(
        r#"INSERT INTO accounts (name, kind) VALUES (?, ?)
           RETURNING id AS "id!: AccountId""#,
        new.name.as_str(),
        new.kind.as_str(),
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(id)
}

pub async fn list_active(conn: &mut SqliteConnection) -> Result<Vec<Account>, db::Error> {
    sqlx::query_as!(
        AccountRow,
        r#"SELECT id AS "id: AccountId", name, kind, archived AS "archived: bool"
           FROM accounts
           WHERE archived = 0
           ORDER BY name"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(AccountRow::into_account)
    .collect()
}

/// Every account, including archived ones.
pub async fn list_all(conn: &mut SqliteConnection) -> Result<Vec<Account>, db::Error> {
    sqlx::query_as!(
        AccountRow,
        r#"SELECT id AS "id: AccountId", name, kind, archived AS "archived: bool"
           FROM accounts
           ORDER BY name"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(AccountRow::into_account)
    .collect()
}

pub async fn update(conn: &mut SqliteConnection, account: &Account) -> Result<(), db::Error> {
    let result = sqlx::query!(
        "UPDATE accounts SET name = ?, kind = ?, archived = ? WHERE id = ?",
        account.name.as_str(),
        account.kind.as_str(),
        account.archived,
        account.id.get(),
    )
    .execute(&mut *conn)
    .await?;

    if result.rows_affected() == 0 {
        return Err(db::Error::NotFound);
    }
    Ok(())
}
