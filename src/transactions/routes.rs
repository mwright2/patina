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
    model::{Allocation, Transaction},
    repo::{self, SaveError},
    split, uncategorized,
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
        .merge(split::router())
        .merge(uncategorized::router())
}

#[derive(Debug, Deserialize)]
struct Filter {
    month: Option<String>,
    /// A category's ID, or `none` for transactions without one.
    category: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CategoryForm {
    /// `Transaction::seen`, from when the page was made.
    seen: String,
    /// A category's ID, or empty for none.
    category: String,
    /// The filter of the page this was sent from, to go back to. The same as
    /// `Filter::category`.
    filter: Option<String>,
}

/// A transaction as the page shows it.
struct Row {
    id: TransactionId,
    seen: String,
    date: NaiveDate,
    payee: String,
    account: Name,
    /// With a filter, only the part of a split transaction that fits it.
    amount: Money,
    /// The whole amount, if it is split.
    split_from: Option<Money>,
    /// The name and amount of every part, if it is split.
    parts: Vec<(String, Money)>,
    /// Only meaningful if it isn't split.
    category_id: Option<CategoryId>,
}

/// Shows only what has one category, or only what has none.
struct CategoryFilter {
    /// `None` for transactions without a category.
    id: Option<CategoryId>,
    name: String,
    /// What the address says, so that links to other months can keep it.
    query: String,
    total: Money,
}

#[derive(Template)]
#[template(path = "transactions/list.html")]
struct ListPage {
    /// `None` when there are no transactions at all.
    month: Option<YearMonth>,
    filter: Option<CategoryFilter>,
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
        Some(month) => month_page(&state, month, filter.category, None).await,
        None => render(&ListPage {
            month: None,
            filter: None,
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

    if let Some(filter) = &form.filter {
        parse_filter(filter)?; // It goes into an address.
    }

    let mut tx = db::begin_write(&state.pool).await?;
    let mut txn = repo::get(&mut tx, TransactionId::new(id)).await?;
    // The month that the page showed. It starts what was seen.
    let month = form.seen.get(..7).and_then(|month| month.parse().ok());
    let month = month.unwrap_or(txn.month());

    let problem = if txn.seen() != form.seen {
        "Nothing was saved, because that transaction has been replaced since this page was opened. \
         This is what is there now."
    } else if txn.allocation.is_split() {
        "That transaction is split, so it can't have a single category."
    } else {
        txn.allocation = Allocation::single(txn.allocation.amount(), category_id);
        match repo::update(&mut tx, &txn).await {
            Ok(()) => {
                tx.commit().await?;
                let filter = match form.filter {
                    Some(filter) => format!("&category={filter}"),
                    None => String::new(),
                };
                let address = format!("/transactions?month={month}{filter}#transaction-{id}");
                return Ok(Redirect::to(&address).into_response());
            }
            Err(SaveError::Archived(_)) => "That category is archived. Choose another one.",
            Err(SaveError::Db(err)) => return Err(err.into()),
        }
    };
    drop(tx); // Rolls back, and frees the write lock before the page is built.

    let page = month_page(&state, month, form.filter, Some(problem)).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

async fn month_page(
    state: &AppState,
    month: YearMonth,
    category: Option<String>,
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

    let mut filter = match category {
        Some(query) => Some(category_filter(&groups, query)?),
        None => None,
    };

    let mut rows = Vec::new();
    // Newest first.
    for txn in transactions.into_iter().rev() {
        let whole = txn.allocation.amount();
        let amount = match &mut filter {
            Some(filter) => {
                let Some(part) = txn.allocation.amount_in(filter.id) else {
                    continue;
                };
                filter.total += part;
                part
            }
            None => whole,
        };
        let parts = match txn.allocation.is_split() {
            true => part_names(&txn, &groups),
            false => Vec::new(),
        };
        rows.push(Row {
            id: txn.id,
            seen: txn.seen(),
            date: txn.date,
            payee: txn.payee,
            account: name_of(&names, txn.account_id)?,
            amount,
            split_from: txn.allocation.is_split().then_some(whole),
            parts,
            category_id: txn.allocation.lines()[0].category_id,
        });
    }

    render(&ListPage {
        month: Some(month),
        filter,
        rows,
        groups,
        problem,
    })
}

/// The category and amount of each part of a split transaction.
fn part_names(txn: &Transaction, groups: &[GroupWithCategories]) -> Vec<(String, Money)> {
    let name = |id: Option<CategoryId>| {
        let mut categories = groups.iter().flat_map(|group| &group.categories);
        let found = categories.find(|category| Some(category.id) == id);
        found.map_or_else(
            || "Uncategorized".to_owned(),
            |found| found.name.to_string(),
        )
    };
    let lines = txn.allocation.lines().iter();
    lines
        .map(|line| (name(line.category_id), line.amount))
        .collect()
}

/// `none` is for transactions without a category.
pub(super) fn parse_filter(query: &str) -> Result<Option<CategoryId>, Error> {
    match query {
        "none" => Ok(None),
        text => Ok(Some(CategoryId::new(
            text.parse().map_err(|_| Error::NotFound)?,
        ))),
    }
}

fn category_filter(groups: &[GroupWithCategories], query: String) -> Result<CategoryFilter, Error> {
    let id = parse_filter(&query)?;
    let name = match id {
        None => "Uncategorized".to_owned(),
        Some(id) => groups
            .iter()
            .flat_map(|group| &group.categories)
            .find(|category| category.id == id)
            .ok_or(Error::NotFound)?
            .name
            .to_string(),
    };
    Ok(CategoryFilter {
        id,
        name,
        query,
        total: Money::ZERO,
    })
}

pub(super) fn name_of(names: &HashMap<AccountId, Name>, id: AccountId) -> Result<Name, db::Error> {
    names
        .get(&id)
        .cloned()
        .ok_or_else(|| db::Error::Corrupt(format!("account {id} is missing")))
}
