//! Dividing a transaction among several categories (0023).

use std::collections::HashMap;

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use serde::Deserialize;

use super::{
    model::{self, DivideError, Part, Transaction},
    repo::{self, SaveError},
    routes::parse_filter,
};
use crate::{
    accounts,
    categories::{self, GroupWithCategories},
    db,
    kernel::{
        CategoryId, Money, Name, TransactionId,
        amount::{AmountError, parse_typed_amount},
    },
    web::{AppState, Error, render},
};

/// How many parts a new form has room for, and how many more each time.
const FIRST_ROWS: usize = 4;
const MORE_ROWS: usize = 4;

/// A form with more parts than this isn't one of ours.
const MAX_ROWS: usize = 100;

pub fn router() -> Router<AppState> {
    Router::new().route("/transactions/{id}/split", get(show).post(save))
}

/// The page this one was opened from, to go back to. It stays in the address.
#[derive(Debug, Default, Deserialize)]
struct Origin {
    /// The month's filter, the same as `Filter::category`.
    category: Option<String>,
    /// From the uncategorized page: how many rows it had skipped (0021).
    uncategorized: Option<usize>,
    /// From the page with one payee's transactions: the ID in its address.
    payee: Option<i64>,
}

impl Origin {
    fn check(&self) -> Result<(), Error> {
        if let Some(filter) = &self.category {
            parse_filter(filter)?; // It goes into an address.
        }
        Ok(())
    }

    fn address(&self, txn: &Transaction) -> String {
        match (self.uncategorized, self.payee) {
            (Some(skip), Some(id)) => format!("/uncategorized/{id}?skip={skip}"),
            (Some(skip), None) => format!("/uncategorized?skip={skip}"),
            (None, _) => {
                let filter = match &self.category {
                    Some(filter) => format!("&category={filter}"),
                    None => String::new(),
                };
                let month = txn.month();
                format!("/transactions?month={month}{filter}#transaction-{}", txn.id)
            }
        }
    }

    /// What follows this page's own address.
    fn query(&self) -> String {
        let mut query = String::new();
        if let Some(filter) = &self.category {
            query += &format!("&category={filter}");
        }
        if let Some(skip) = self.uncategorized {
            query += &format!("&uncategorized={skip}");
        }
        if let Some(id) = self.payee {
            query += &format!("&payee={id}");
        }
        query.replacen('&', "?", 1)
    }
}

/// What the form sent: `amount-N` and `category-N` for each part from 0 on,
/// `seen` and `was` for what the page showed, and `then` for the button.
type Sent = HashMap<String, String>;

/// A part as typed, so that a rejected one can be shown again.
#[derive(Debug, Default)]
struct Row {
    amount: String,
    category_id: Option<CategoryId>,
    error: Option<AmountError>,
}

impl Row {
    fn is_blank(&self) -> bool {
        self.amount.trim().is_empty() && self.category_id.is_none()
    }

    /// A blank amount is for what the other parts leave.
    fn parse(&self) -> Result<Part, AmountError> {
        let amount = match self.amount.trim() {
            "" => None,
            text => Some(parse_typed_amount(text)?),
        };
        Ok(Part {
            amount,
            category_id: self.category_id,
        })
    }
}

#[derive(Template)]
#[template(path = "transactions/split.html")]
struct Page {
    txn: Transaction,
    account: Name,
    origin: Origin,
    rows: Vec<Row>,
    groups: Vec<GroupWithCategories>,
    problem: Option<String>,
}

impl Page {
    /// The amount as the form talks about it, without the direction.
    fn whole(&self) -> Money {
        model::along(self.txn.allocation.amount(), self.txn.allocation.amount())
    }

    /// The category to offer even if it is archived (0011).
    fn kept(&self, row: &Row) -> Option<CategoryId> {
        row.category_id.filter(|&id| self.txn.uses_category(id))
    }
}

/// The parts that are saved now. One that isn't split has a single part, whose
/// amount is left blank so that it gets what the new parts leave.
fn stored_rows(txn: &Transaction) -> Vec<Row> {
    let whole = txn.allocation.amount();
    let lines = txn.allocation.lines().iter();
    lines
        .map(|line| Row {
            amount: match txn.allocation.is_split() {
                true => model::along(whole, line.amount).to_string(),
                false => String::new(),
            },
            category_id: line.category_id,
            error: None,
        })
        .collect()
}

fn sent_rows(sent: &Sent) -> Result<Vec<Row>, Error> {
    let mut rows = Vec::new();
    while let Some(amount) = sent.get(&format!("amount-{}", rows.len())) {
        let category = sent.get(&format!("category-{}", rows.len()));
        let category_id = match category.map_or("", String::as_str) {
            "" => None,
            text => Some(CategoryId::new(text.parse().map_err(|_| Error::NotFound)?)),
        };
        if rows.len() == MAX_ROWS {
            return Err(Error::NotFound);
        }
        rows.push(Row {
            amount: amount.clone(),
            category_id,
            error: None,
        });
    }
    Ok(rows)
}

async fn show(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(origin): Query<Origin>,
) -> Result<Html<String>, Error> {
    origin.check()?;
    page(&state, TransactionId::new(id), origin, None, None).await
}

async fn save(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(origin): Query<Origin>,
    Form(sent): Form<Sent>,
) -> Result<Response, Error> {
    origin.check()?;
    let id = TransactionId::new(id);
    let mut rows = sent_rows(&sent)?;
    if sent.get("then").is_some_and(|then| then == "more") {
        let length = (rows.len() + MORE_ROWS).min(MAX_ROWS);
        rows.resize_with(length, Row::default);
        let page = page(&state, id, origin, Some(rows), None).await?;
        return Ok(page.into_response());
    }

    let mut tx = db::begin_write(&state.pool).await?;
    let mut txn = repo::get(&mut tx, id).await?;

    let field = |name: &str| sent.get(name).map_or("", String::as_str);
    let (rows, problem) = if field("seen") != txn.seen() || field("was") != txn.allocation.seen() {
        let problem = "Nothing was saved, because this transaction has changed since the page was \
                       opened. This is what is there now.";
        (None, problem.to_owned())
    } else {
        match divide(&txn, &mut rows) {
            Err(problem) => (Some(rows), problem),
            Ok(allocation) => {
                txn.allocation = allocation;
                match repo::update(&mut tx, &txn).await {
                    Ok(()) => {
                        tx.commit().await?;
                        return Ok(Redirect::to(&origin.address(&txn)).into_response());
                    }
                    Err(SaveError::Archived(_)) => {
                        let problem = "Nothing was saved, because a category you chose has been \
                                       archived. Choose another one.";
                        (Some(rows), problem.to_owned())
                    }
                    Err(SaveError::Db(err)) => return Err(err.into()),
                }
            }
        }
    };
    drop(tx); // Rolls back, and frees the write lock before the page is built.

    let page = page(&state, id, origin, rows, Some(problem)).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

/// Reads the parts, and marks those that can't be read.
fn divide(txn: &Transaction, rows: &mut [Row]) -> Result<model::Allocation, String> {
    let mut parts = Vec::new();
    for row in rows.iter_mut().filter(|row| !row.is_blank()) {
        match row.parse() {
            Ok(part) => parts.push(part),
            Err(error) => row.error = Some(error),
        }
    }
    if rows.iter().any(|row| row.error.is_some()) {
        return Err("Nothing was saved. Correct the marked amounts first.".to_owned());
    }
    model::divide(txn.allocation.amount(), &parts)
        .map_err(|error: DivideError| format!("Nothing was saved. {error}"))
}

/// `rows` is `None` to show what is saved now.
async fn page(
    state: &AppState,
    id: TransactionId,
    origin: Origin,
    rows: Option<Vec<Row>>,
    problem: Option<String>,
) -> Result<Html<String>, Error> {
    // One transaction, so that every query sees the same data (0008).
    let mut tx = state.pool.begin().await?;
    let txn = repo::get(&mut tx, id).await?;
    let account = accounts::repo::get(&mut tx, txn.account_id).await?;
    let groups = categories::repo::list_all(&mut tx).await?;
    drop(tx);

    let rows = rows.unwrap_or_else(|| {
        let mut rows = stored_rows(&txn);
        // Always room for another part.
        let length = FIRST_ROWS.max(rows.len() + 1);
        rows.resize_with(length, Row::default);
        rows
    });
    render(&Page {
        txn,
        account: account.name,
        origin,
        rows,
        groups,
        problem,
    })
}
