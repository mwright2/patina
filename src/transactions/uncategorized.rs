//! Everything without a category, from every month (0021).

use std::collections::{HashMap, HashSet};

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use chrono::NaiveDate;
use serde::Deserialize;

use super::{
    model::{self, Allocation, Transaction},
    repo::{self, SaveError},
    routes::name_of,
};
use crate::{
    accounts,
    categories::{self, GroupWithCategories},
    db,
    kernel::{CategoryId, Money, Name, TransactionId},
    web::{AppState, Error, render},
};

/// Every row has a picker of about 3 KB (0018).
const ROWS_PER_PAGE: usize = 50;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/uncategorized", get(show).post(save))
        .route("/uncategorized/{id}", get(show).post(save))
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    /// How many rows to pass over.
    #[serde(default)]
    skip: usize,
}

/// Which page this is.
#[derive(Debug, Clone, Copy)]
struct Place {
    /// `None` for one row per payee. A transaction's ID for one row per
    /// transaction with the same payee. The payee itself would be logged with
    /// the address (0014, 0019).
    payee_of: Option<TransactionId>,
    skip: usize,
}

impl Place {
    fn address(self) -> String {
        match self.payee_of {
            Some(id) => format!("/uncategorized/{id}?skip={}", self.skip),
            None => format!("/uncategorized?skip={}", self.skip),
        }
    }

    /// Where to split a transaction and then come back here (0023).
    fn split_address(self, id: TransactionId) -> String {
        let payee = match self.payee_of {
            Some(payee_of) => format!("&payee={payee_of}"),
            None => String::new(),
        };
        format!(
            "/transactions/{id}/split?uncategorized={}{payee}",
            self.skip
        )
    }
}

/// A payee, or one transaction of a payee.
struct Row {
    /// The transaction, or the payee's newest one.
    id: TransactionId,
    /// `Transaction::seen` for one transaction, or else the payee.
    seen: String,
    date: NaiveDate,
    payee: String,
    count: usize,
    amount: Money,
    /// Only for one transaction.
    account: Option<Name>,
}

/// A split transaction with a part that has no category.
struct SplitRow {
    id: TransactionId,
    date: NaiveDate,
    payee: String,
    part: Money,
    whole: Money,
}

#[derive(Template)]
#[template(path = "transactions/uncategorized.html")]
struct Page {
    place: Place,
    /// If it shows the transactions of one payee.
    payee: Option<String>,
    rows: Vec<Row>,
    /// How many rows there are on all pages.
    total_rows: usize,
    /// How many transactions those rows stand for.
    left: usize,
    splits: Vec<SplitRow>,
    groups: Vec<GroupWithCategories>,
    sent: Sent,
    /// Rows whose chosen category can't be used.
    refused: HashSet<TransactionId>,
}

impl Page {
    fn has_next(&self) -> bool {
        self.place.skip + self.rows.len() < self.total_rows
    }

    fn is_chosen(&self, row: &Row, category: &CategoryId) -> bool {
        self.sent
            .get(&format!("category-{}", row.id))
            .is_some_and(|text| *text == category.to_string())
    }
}

/// What the form sent. For each row, `seen-ID` and `category-ID`, which is
/// empty if nothing was chosen. `then` is the button that was pressed.
type Sent = HashMap<String, String>;

/// A row for which a category was chosen.
struct Choice {
    id: TransactionId,
    /// The same as `Row::seen`.
    seen: String,
    category_id: CategoryId,
}

fn choices(sent: &Sent) -> Result<Vec<Choice>, Error> {
    let mut choices = Vec::new();
    for (field, category) in sent {
        let Some(id) = field.strip_prefix("category-") else {
            continue;
        };
        if category.is_empty() {
            continue;
        }
        choices.push(Choice {
            id: TransactionId::new(id.parse().map_err(|_| Error::NotFound)?),
            seen: sent
                .get(&format!("seen-{id}"))
                .ok_or(Error::NotFound)?
                .clone(),
            category_id: CategoryId::new(category.parse().map_err(|_| Error::NotFound)?),
        });
    }
    Ok(choices)
}

/// `id` is `None` at `/uncategorized`, which has no ID in its address.
fn place(id: Option<Path<i64>>, query: PageQuery) -> Place {
    Place {
        payee_of: id.map(|Path(id)| TransactionId::new(id)),
        skip: query.skip,
    }
}

async fn show(
    State(state): State<AppState>,
    id: Option<Path<i64>>,
    Query(query): Query<PageQuery>,
) -> Result<Html<String>, Error> {
    page(&state, place(id, query), Sent::new(), HashSet::new()).await
}

/// Saves every choice, or none of them if one can't be used.
async fn save(
    State(state): State<AppState>,
    id: Option<Path<i64>>,
    Query(query): Query<PageQuery>,
    Form(sent): Form<Sent>,
) -> Result<Response, Error> {
    let place = place(id, query);
    let choices = choices(&sent)?;
    let mut refused = HashSet::new();

    let mut tx = db::begin_write(&state.pool).await?;
    // Only what still has no category is changed, so an old page can't undo a
    // choice that was made since.
    let mut left = repo::list_uncategorized(&mut tx).await?;
    left.retain(|txn| !txn.allocation.is_split());
    for choice in &choices {
        for txn in left.iter_mut().filter(|txn| fits(place, choice, txn)) {
            let category_id = Some(choice.category_id);
            txn.allocation = Allocation::single(txn.allocation.amount(), category_id);
            match repo::update(&mut tx, txn).await {
                Ok(()) => {}
                Err(SaveError::Archived(_)) => {
                    refused.insert(choice.id);
                    break;
                }
                Err(SaveError::Db(err)) => return Err(err.into()),
            }
        }
    }

    if refused.is_empty() {
        tx.commit().await?;
        let address = next_address(place, &sent, choices.len())?;
        return Ok(Redirect::to(&address).into_response());
    }
    drop(tx); // Rolls back, and frees the write lock before the page is built.

    let page = page(&state, place, sent, refused).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

/// Whether a choice is for this transaction.
fn fits(place: Place, choice: &Choice, txn: &Transaction) -> bool {
    match place.payee_of {
        None => model::is_same_payee(&txn.payee, &choice.seen),
        Some(_) => txn.id == choice.id && txn.seen() == choice.seen,
    }
}

/// Where the button that was pressed leads, now that `saved` rows are gone.
fn next_address(place: Place, sent: &Sent, saved: usize) -> Result<String, Error> {
    let then = sent.get("then").map_or("", String::as_str);
    let address = match then.split_once('-') {
        Some(("rule", id)) => {
            let id: i64 = id.parse().map_err(|_| Error::NotFound)?;
            format!("/rules/new?transaction={id}&uncategorized={}", place.skip)
        }
        Some(("split", id)) => {
            let id: i64 = id.parse().map_err(|_| Error::NotFound)?;
            place.split_address(TransactionId::new(id))
        }
        Some(("each", id)) => {
            let id: i64 = id.parse().map_err(|_| Error::NotFound)?;
            format!("/uncategorized/{id}")
        }
        _ => {
            let shown = sent.keys().filter(|key| key.starts_with("seen-")).count();
            let skip = match then {
                "next" => place.skip.saturating_add(shown.saturating_sub(saved)),
                "previous" => place.skip.saturating_sub(ROWS_PER_PAGE),
                _ => place.skip,
            };
            Place { skip, ..place }.address()
        }
    };
    Ok(address)
}

async fn page(
    state: &AppState,
    mut place: Place,
    sent: Sent,
    refused: HashSet<TransactionId>,
) -> Result<Html<String>, Error> {
    // One transaction, so that every query sees the same data (0008).
    let mut tx = state.pool.begin().await?;
    let payee = match place.payee_of {
        Some(id) => Some(repo::get(&mut tx, id).await?.payee),
        None => None,
    };
    let mut transactions = repo::list_uncategorized(&mut tx).await?;
    let mut names = HashMap::new();
    for account in accounts::repo::list_all(&mut tx).await? {
        names.insert(account.id, account.name);
    }
    let groups = categories::repo::list_all(&mut tx).await?;
    drop(tx);

    if let Some(payee) = &payee {
        transactions.retain(|txn| model::is_same_payee(&txn.payee, payee));
    }
    let (splits, singles): (Vec<_>, Vec<_>) = transactions
        .into_iter()
        .partition(|txn| txn.allocation.is_split());

    let left = singles.len();
    let mut rows = match payee {
        None => payee_rows(&singles),
        Some(_) => {
            // Newest first.
            let rows = singles.into_iter().rev().map(|txn| {
                Ok(Row {
                    id: txn.id,
                    seen: txn.seen(),
                    date: txn.date,
                    account: Some(name_of(&names, txn.account_id)?),
                    amount: txn.allocation.amount(),
                    payee: txn.payee,
                    count: 1,
                })
            });
            rows.collect::<Result<_, db::Error>>()?
        }
    };

    let total_rows = rows.len();
    if place.skip >= total_rows {
        // What was there has been categorized. Show the last page instead.
        place.skip = total_rows.saturating_sub(ROWS_PER_PAGE);
    }
    rows.drain(..place.skip);
    rows.truncate(ROWS_PER_PAGE);

    render(&Page {
        place,
        payee,
        rows,
        total_rows,
        left,
        splits: splits.into_iter().rev().filter_map(split_row).collect(),
        groups,
        sent,
        refused,
    })
}

fn payee_rows(transactions: &[Transaction]) -> Vec<Row> {
    model::group_by_payee(transactions)
        .into_iter()
        .map(|group| Row {
            id: group.newest,
            seen: group.payee.clone(),
            date: group.date,
            payee: group.payee,
            count: group.count,
            amount: group.total,
            account: None,
        })
        .collect()
}

fn split_row(txn: Transaction) -> Option<SplitRow> {
    Some(SplitRow {
        id: txn.id,
        date: txn.date,
        part: txn.allocation.amount_in(None)?,
        whole: txn.allocation.amount(),
        payee: txn.payee,
    })
}
