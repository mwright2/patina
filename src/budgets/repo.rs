use std::collections::HashMap;

use sqlx::{Sqlite, SqliteConnection, Transaction};

use super::model::{Applies, Changes, History};
use crate::{
    db,
    kernel::{CategoryId, Money, YearMonth},
};

/// Months are stored as YYYY-MM, which sorts by date.
fn parse_month(text: &str) -> Result<YearMonth, db::Error> {
    text.parse()
        .map_err(|_| db::Error::Corrupt(format!("budget month {text:?}")))
}

/// What is needed to work out a month, by category. Categories without any of
/// it are left out. Several queries, so call it in a transaction (0008).
pub async fn load(
    conn: &mut SqliteConnection,
    month: YearMonth,
) -> Result<HashMap<CategoryId, History>, db::Error> {
    let mut histories: HashMap<CategoryId, History> = HashMap::new();
    let last = month.to_string();

    let amounts = sqlx::query!(
        r#"SELECT category_id AS "category_id: CategoryId", month,
                  one_month AS "one_month: bool", amount AS "amount: Money"
           FROM budget_amounts
           WHERE month <= ?"#,
        last,
    )
    .fetch_all(&mut *conn)
    .await?;
    for row in amounts {
        let history = histories.entry(row.category_id).or_default();
        let list = if row.one_month {
            &mut history.one_month_amounts
        } else {
            &mut history.amounts
        };
        list.insert(parse_month(&row.month)?, row.amount);
    }

    let carry_overs = sqlx::query!(
        r#"SELECT category_id AS "category_id: CategoryId", month,
                  starting_amount AS "starting_amount: Money"
           FROM budget_carry_overs
           WHERE month <= ?"#,
        last,
    )
    .fetch_all(&mut *conn)
    .await?;
    for row in carry_overs {
        let history = histories.entry(row.category_id).or_default();
        let month = parse_month(&row.month)?;
        history.carry_overs.insert(month, row.starting_amount);
    }

    // Back to the first month that anything is carried from. The month before
    // is always read, because the edit page shows it.
    let first = histories
        .values()
        .filter_map(|history| history.carry_over_start(month))
        .map(|(start, _)| start)
        .fold(month.prev(), YearMonth::min);

    let actuals = sqlx::query!(
        r#"SELECT l.category_id AS "category_id!: CategoryId",
                  strftime('%Y-%m', t.posted_on) AS "month!: String",
                  sum(CASE g.kind WHEN 'income' THEN l.amount ELSE -l.amount END)
                      AS "actual!: Money"
           FROM transactions t
           JOIN transaction_lines l ON l.transaction_id = t.id
           JOIN categories c ON c.id = l.category_id
           JOIN category_groups g ON g.id = c.group_id
           WHERE t.posted_on >= ? AND t.posted_on < ?
           GROUP BY 1, 2"#,
        first.first_day(),
        month.next().first_day(),
    )
    .fetch_all(&mut *conn)
    .await?;
    for row in actuals {
        let history = histories.entry(row.category_id).or_default();
        history.actuals.insert(parse_month(&row.month)?, row.actual);
    }

    Ok(histories)
}

/// Transactions in a month that have no category, or a part without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Uncategorized {
    pub count: i64,
    pub money_out: Money,
    pub money_in: Money,
}

pub async fn uncategorized(
    conn: &mut SqliteConnection,
    month: YearMonth,
) -> Result<Uncategorized, db::Error> {
    let found = sqlx::query_as!(
        Uncategorized,
        r#"SELECT count(DISTINCT t.id) AS "count!: i64",
                  coalesce(sum(-min(l.amount, 0)), 0) AS "money_out!: Money",
                  coalesce(sum(max(l.amount, 0)), 0) AS "money_in!: Money"
           FROM transactions t
           JOIN transaction_lines l ON l.transaction_id = t.id
           WHERE l.category_id IS NULL AND t.posted_on >= ? AND t.posted_on < ?"#,
        month.first_day(),
        month.next().first_day(),
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(found)
}

/// Sets a category's budget. `None` is no budget.
pub async fn set_amount(
    tx: &mut Transaction<'_, Sqlite>,
    category_id: CategoryId,
    month: YearMonth,
    amount: Option<Money>,
    applies: Applies,
) -> Result<(), db::Error> {
    let month = month.to_string();
    if applies == Applies::Onward {
        // An amount for this month only would hide the new one.
        sqlx::query!(
            "DELETE FROM budget_amounts WHERE category_id = ? AND month = ? AND one_month = 1",
            category_id,
            month,
        )
        .execute(&mut **tx)
        .await?;
    }

    sqlx::query!(
        "INSERT INTO budget_amounts (category_id, month, one_month, amount) VALUES (?, ?, ?, ?)
         ON CONFLICT (category_id, month, one_month) DO UPDATE SET amount = excluded.amount",
        category_id,
        month,
        applies == Applies::OneMonth,
        amount,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Starts carrying over in a month, in place of every later change. To move an
/// earlier start, pass its month as `replaces`.
pub async fn start_carry_over(
    tx: &mut Transaction<'_, Sqlite>,
    category_id: CategoryId,
    month: YearMonth,
    amount: Money,
    replaces: Option<YearMonth>,
) -> Result<(), db::Error> {
    let first = replaces.map_or(month, |old| old.min(month));
    delete_carry_overs_from(tx, category_id, first).await?;
    insert_carry_over(tx, category_id, month, Some(amount)).await
}

/// Stops carrying over from a month on, in place of every later change.
pub async fn stop_carry_over(
    tx: &mut Transaction<'_, Sqlite>,
    category_id: CategoryId,
    month: YearMonth,
) -> Result<(), db::Error> {
    delete_carry_overs_from(tx, category_id, month).await?;
    insert_carry_over(tx, category_id, month, None).await
}

async fn delete_carry_overs_from(
    conn: &mut SqliteConnection,
    category_id: CategoryId,
    month: YearMonth,
) -> Result<(), db::Error> {
    sqlx::query!(
        "DELETE FROM budget_carry_overs WHERE category_id = ? AND month >= ?",
        category_id,
        month.to_string(),
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn insert_carry_over(
    conn: &mut SqliteConnection,
    category_id: CategoryId,
    month: YearMonth,
    starting_amount: Option<Money>,
) -> Result<(), db::Error> {
    sqlx::query!(
        "INSERT INTO budget_carry_overs (category_id, month, starting_amount) VALUES (?, ?, ?)",
        category_id,
        month.to_string(),
        starting_amount,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Every time a category's carrying over starts or stops.
pub async fn list_carry_overs(
    conn: &mut SqliteConnection,
    category_id: CategoryId,
) -> Result<Changes, db::Error> {
    sqlx::query!(
        r#"SELECT month, starting_amount AS "starting_amount: Money"
           FROM budget_carry_overs
           WHERE category_id = ?"#,
        category_id,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|row| Ok((parse_month(&row.month)?, row.starting_amount)))
    .collect()
}
