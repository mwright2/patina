use std::collections::HashMap;

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::NaiveDate;
use serde::Deserialize;

use super::{
    model::Allocation,
    repo::{self, SaveError},
};
use crate::{
    accounts,
    categories::{self, GroupWithCategories},
    db,
    kernel::{AccountId, CategoryId, Money, Name, TransactionId, YearMonth},
    web::{AppState, Error, render},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/transactions", get(list))
        .route("/transactions/{id}/category", post(categorize))
}

#[derive(Debug, Deserialize)]
struct Filter {
    month: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CategoryForm {
    /// A category's ID, or empty for none.
    category: String,
}

/// A transaction as the page shows it.
struct Row {
    id: TransactionId,
    date: NaiveDate,
    payee: String,
    account: Name,
    amount: Money,
    is_split: bool,
    /// Only meaningful if it isn't split.
    category_id: Option<CategoryId>,
}

#[derive(Template)]
#[template(path = "transactions/list.html")]
struct ListPage {
    /// `None` when there are no transactions at all.
    month: Option<YearMonth>,
    rows: Vec<Row>,
    groups: Vec<GroupWithCategories>,
    problem: Option<&'static str>,
}

async fn list(
    State(state): State<AppState>,
    Query(filter): Query<Filter>,
) -> Result<Html<String>, Error> {
    let month = match filter.month {
        Some(text) => Some(text.parse().map_err(|_| Error::NotFound)?),
        None => {
            let mut conn = state.pool.acquire().await?;
            repo::latest_month(&mut conn).await?
        }
    };

    match month {
        Some(month) => month_page(&state, month, None).await,
        None => render(&ListPage {
            month: None,
            rows: Vec::new(),
            groups: Vec::new(),
            problem: None,
        }),
    }
}

/// Sets the category of a transaction that isn't split.
async fn categorize(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<CategoryForm>,
) -> Result<Response, Error> {
    let category_id = match form.category.as_str() {
        "" => None,
        text => Some(CategoryId::new(text.parse().map_err(|_| Error::NotFound)?)),
    };

    let mut tx = db::begin_write(&state.pool).await?;
    let mut txn = repo::get(&mut tx, TransactionId::new(id)).await?;
    let month = txn.month();

    let problem = if txn.allocation.is_split() {
        "That transaction is split, so it can't have a single category."
    } else {
        txn.allocation = Allocation::single(txn.allocation.amount(), category_id);
        match repo::update(&mut tx, &txn).await {
            Ok(()) => {
                tx.commit().await?;
                let address = format!("/transactions?month={month}#transaction-{id}");
                return Ok(Redirect::to(&address).into_response());
            }
            Err(SaveError::Archived(_)) => "That category is archived. Choose another one.",
            Err(SaveError::Db(err)) => return Err(err.into()),
        }
    };
    drop(tx); // Rolls back, and frees the write lock before the page is built.

    let page = month_page(&state, month, Some(problem)).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

async fn month_page(
    state: &AppState,
    month: YearMonth,
    problem: Option<&'static str>,
) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;

    // Accounts and categories are read after the transactions, so that every
    // one a transaction uses is there.
    let transactions = repo::list_in_month(&mut conn, month).await?;
    let mut names = HashMap::new();
    for account in accounts::repo::list_all(&mut conn).await? {
        names.insert(account.id, account.name);
    }
    let groups = categories::repo::list_all(&mut conn).await?;

    let rows = transactions
        .into_iter()
        .rev() // Newest first.
        .map(|txn| {
            Ok(Row {
                id: txn.id,
                date: txn.date,
                payee: txn.payee,
                account: name_of(&names, txn.account_id)?,
                amount: txn.allocation.amount(),
                is_split: txn.allocation.is_split(),
                category_id: txn.allocation.lines()[0].category_id,
            })
        })
        .collect::<Result<_, db::Error>>()?;

    render(&ListPage {
        month: Some(month),
        rows,
        groups,
        problem,
    })
}

fn name_of(names: &HashMap<AccountId, Name>, id: AccountId) -> Result<Name, db::Error> {
    names
        .get(&id)
        .cloned()
        .ok_or_else(|| db::Error::Corrupt(format!("account {id} is missing")))
}
