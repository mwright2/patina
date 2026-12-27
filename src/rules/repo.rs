use chrono::NaiveDate;
use sqlx::{Sqlite, SqliteConnection, Transaction};

use super::model::{self, Match, NewRule, Pattern, Rule};
use crate::{
    db,
    kernel::{CategoryId, Money, RuleId, TransactionId},
    transactions::{
        Allocation,
        repo::{self as transactions_repo, SaveError},
    },
};

struct RuleRow {
    id: RuleId,
    pattern: String,
    category_id: CategoryId,
}

impl RuleRow {
    fn into_rule(self) -> Result<Rule, db::Error> {
        let id = self.id;
        Ok(Rule {
            id,
            pattern: Pattern::new(&self.pattern)
                .ok_or_else(|| db::Error::Corrupt(format!("rule {id}: blank pattern")))?,
            category_id: self.category_id,
        })
    }
}

/// Every rule, sorted by pattern.
pub async fn list_all(conn: &mut SqliteConnection) -> Result<Vec<Rule>, db::Error> {
    sqlx::query_as!(
        RuleRow,
        r#"SELECT id AS "id: RuleId", pattern, category_id AS "category_id: CategoryId"
           FROM category_rules
           ORDER BY pattern"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(RuleRow::into_rule)
    .collect()
}

/// The rules that can be used: those whose category isn't archived.
pub async fn list_active(conn: &mut SqliteConnection) -> Result<Vec<Rule>, db::Error> {
    sqlx::query_as!(
        RuleRow,
        r#"SELECT r.id AS "id: RuleId", r.pattern, r.category_id AS "category_id: CategoryId"
           FROM category_rules r
           JOIN categories c ON c.id = r.category_id
           JOIN category_groups g ON g.id = c.group_id
           WHERE c.archived = 0 AND g.archived = 0"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(RuleRow::into_rule)
    .collect()
}

pub async fn get(conn: &mut SqliteConnection, id: RuleId) -> Result<Rule, db::Error> {
    sqlx::query_as!(
        RuleRow,
        r#"SELECT id AS "id: RuleId", pattern, category_id AS "category_id: CategoryId"
           FROM category_rules
           WHERE id = ?"#,
        id,
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(db::Error::NotFound)?
    .into_rule()
}

pub async fn insert(conn: &mut SqliteConnection, new: &NewRule) -> Result<RuleId, db::Error> {
    let id = sqlx::query_scalar!(
        r#"INSERT INTO category_rules (pattern, category_id) VALUES (?, ?)
           RETURNING id AS "id!: RuleId""#,
        new.pattern.as_str(),
        new.category_id,
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(id)
}

pub async fn update(conn: &mut SqliteConnection, rule: &Rule) -> Result<(), db::Error> {
    let result = sqlx::query!(
        "UPDATE category_rules SET pattern = ?, category_id = ? WHERE id = ?",
        rule.pattern.as_str(),
        rule.category_id,
        rule.id,
    )
    .execute(&mut *conn)
    .await?;

    if result.rows_affected() == 0 {
        return Err(db::Error::NotFound);
    }
    Ok(())
}

/// Deletes a rule. What it categorized stays as it is.
pub async fn delete(conn: &mut SqliteConnection, id: RuleId) -> Result<(), db::Error> {
    let result = sqlx::query!("DELETE FROM category_rules WHERE id = ?", id)
        .execute(&mut *conn)
        .await?;

    if result.rows_affected() == 0 {
        return Err(db::Error::NotFound);
    }
    Ok(())
}

/// The transactions that `apply` would change, newest first: those without a
/// category, and with `overwrite` also those with a different one. Split
/// transactions are left alone, and so are those that another rule fits better.
/// `id` is `None` for a rule that hasn't been saved.
pub async fn list_matches(
    conn: &mut SqliteConnection,
    id: Option<RuleId>,
    pattern: &Pattern,
    category_id: Option<CategoryId>,
    overwrite: bool,
) -> Result<Vec<Match>, db::Error> {
    let mut matches = sqlx::query_as!(
        Match,
        r#"SELECT t.id AS "id: TransactionId", t.posted_on AS "date: NaiveDate", t.payee,
                  t.amount AS "amount: Money", l.category_id AS "category_id: CategoryId"
           FROM transactions t
           JOIN transaction_lines l ON l.transaction_id = t.id
           WHERE (l.category_id IS NULL OR ?)
             AND NOT EXISTS (
                 SELECT 1 FROM transaction_lines other
                 WHERE other.transaction_id = t.id AND other.position > 0
             )
           ORDER BY t.posted_on DESC, t.id DESC"#,
        overwrite,
    )
    .fetch_all(&mut *conn)
    .await?;

    let mut others = list_active(conn).await?;
    others.retain(|rule| Some(rule.id) != id);
    // A new rule will be the newest.
    let rank = model::rank(pattern, id.unwrap_or(RuleId::new(i64::MAX)));

    // In Rust, so that a preview and an import can't disagree on what matches.
    matches.retain(|m| {
        (m.category_id.is_none() || m.category_id != category_id)
            && pattern.matches(&m.payee)
            && model::find(&others, &m.payee)
                .is_none_or(|other| model::rank(&other.pattern, other.id) < rank)
    });
    Ok(matches)
}

/// Categorizes what `list_matches` returns for a rule.
pub async fn apply(
    tx: &mut Transaction<'_, Sqlite>,
    rule: &Rule,
    overwrite: bool,
) -> Result<(), SaveError> {
    let category_id = Some(rule.category_id);
    let matches = list_matches(tx, Some(rule.id), &rule.pattern, category_id, overwrite).await?;
    for found in matches {
        let mut txn = transactions_repo::get(tx, found.id).await?;
        txn.allocation = Allocation::single(txn.allocation.amount(), category_id);
        transactions_repo::update(tx, &txn).await?;
    }
    Ok(())
}
