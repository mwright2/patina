use std::collections::HashMap;

use askama::Template;
use axum::{
    Router,
    extract::{Query, State},
    response::Html,
    routing::get,
};
use chrono::NaiveDate;
use serde::Deserialize;

use super::repo;
use crate::{
    accounts, db,
    kernel::{AccountId, Money, Name, YearMonth},
    web::{AppState, Error, render},
};

pub fn router() -> Router<AppState> {
    Router::new().route("/transactions", get(list))
}

#[derive(Debug, Deserialize)]
struct Filter {
    month: Option<String>,
}

/// A transaction as the page shows it.
struct Row {
    date: NaiveDate,
    payee: String,
    account: Name,
    amount: Money,
}

#[derive(Template)]
#[template(path = "transactions/list.html")]
struct ListPage {
    /// `None` when there are no transactions at all.
    month: Option<YearMonth>,
    rows: Vec<Row>,
}

async fn list(
    State(state): State<AppState>,
    Query(filter): Query<Filter>,
) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    let month = match filter.month {
        Some(text) => Some(text.parse().map_err(|_| Error::NotFound)?),
        None => repo::latest_month(&mut conn).await?,
    };
    let Some(month) = month else {
        return render(&ListPage {
            month: None,
            rows: Vec::new(),
        });
    };

    // Accounts are read second, so that every transaction's account is there.
    let transactions = repo::list_in_month(&mut conn, month).await?;
    let mut names = HashMap::new();
    for account in accounts::repo::list_all(&mut conn).await? {
        names.insert(account.id, account.name);
    }

    let rows = transactions
        .into_iter()
        .rev() // Newest first.
        .map(|txn| {
            Ok(Row {
                date: txn.date,
                payee: txn.payee,
                account: name_of(&names, txn.account_id)?,
                amount: txn.allocation.amount(),
            })
        })
        .collect::<Result<_, db::Error>>()?;

    render(&ListPage {
        month: Some(month),
        rows,
    })
}

fn name_of(names: &HashMap<AccountId, Name>, id: AccountId) -> Result<Name, db::Error> {
    names
        .get(&id)
        .cloned()
        .ok_or_else(|| db::Error::Corrupt(format!("account {id} is missing")))
}
