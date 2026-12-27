use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
use serde::Deserialize;

use super::{
    model::{self, Balance, Check, Current, NewBalance},
    repo,
};
use crate::{
    accounts::{self, Account},
    db,
    kernel::{
        AccountId, BalanceId,
        amount::{AmountError, parse_typed_amount},
    },
    transactions::repo::SaveError,
    web::{AppState, Error, render},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/accounts/{id}/balances", get(show).post(create))
        .route("/accounts/{id}/balances/{balance_id}/delete", post(delete))
}

/// The form exactly as typed, so a rejected one can be shown again.
#[derive(Debug, Deserialize)]
struct BalanceForm {
    date: String,
    amount: String,
}

#[derive(Debug, Default)]
struct BalanceErrors {
    date: Option<&'static str>,
    amount: Option<AmountError>,
}

struct Row {
    balance: Balance,
    /// `None` for the oldest one.
    check: Option<Check>,
}

#[derive(Template)]
#[template(path = "balances/list.html")]
struct Page {
    account: Account,
    current: Option<Current>,
    /// Newest first.
    rows: Vec<Row>,
    today: NaiveDate,
    form: BalanceForm,
    errors: BalanceErrors,
}

impl BalanceForm {
    fn parse(
        &self,
        account_id: AccountId,
        now: NaiveDateTime,
    ) -> Result<NewBalance, BalanceErrors> {
        let as_of = NaiveDate::parse_from_str(self.date.trim(), "%Y-%m-%d")
            .ok()
            .filter(|date| date.year() >= 1900)
            .ok_or("Enter a date as YYYY-MM-DD, such as 2026-12-31.")
            .and_then(|date| model::moment(date, now).ok_or("That day hasn't come yet."));
        match (as_of, parse_typed_amount(&self.amount)) {
            (Ok(as_of), Ok(amount)) => Ok(NewBalance {
                account_id,
                as_of,
                amount,
            }),
            (as_of, amount) => Err(BalanceErrors {
                date: as_of.err(),
                amount: amount.err(),
            }),
        }
    }
}

async fn show(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Html<String>, Error> {
    let form = BalanceForm {
        date: Local::now().date_naive().to_string(),
        amount: String::new(),
    };
    page(&state, AccountId::new(id), form, BalanceErrors::default()).await
}

async fn create(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<BalanceForm>,
) -> Result<Response, Error> {
    let id = AccountId::new(id);
    let errors = match form.parse(id, Local::now().naive_local()) {
        Err(errors) => errors,
        Ok(new) => match save(&state, &new).await {
            Ok(()) => return Ok(back_to_list(id).into_response()),
            Err(SaveError::Archived(_)) => BalanceErrors {
                date: Some("This account is archived."),
                ..Default::default()
            },
            Err(SaveError::Db(err)) => return Err(err.into()),
        },
    };

    let page = page(&state, id, form, errors).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

async fn save(state: &AppState, new: &NewBalance) -> Result<(), SaveError> {
    let mut tx = db::begin_write(&state.pool).await?;
    repo::save(&mut tx, new, None).await?;
    tx.commit().await?;
    Ok(())
}

async fn delete(
    State(state): State<AppState>,
    Path((id, balance_id)): Path<(i64, i64)>,
) -> Result<Redirect, Error> {
    let id = AccountId::new(id);
    let mut tx = db::begin_write(&state.pool).await?;
    repo::delete_typed(&mut tx, id, BalanceId::new(balance_id)).await?;
    tx.commit().await?;
    Ok(back_to_list(id))
}

fn back_to_list(id: AccountId) -> Redirect {
    Redirect::to(&format!("/accounts/{id}/balances"))
}

async fn page(
    state: &AppState,
    id: AccountId,
    form: BalanceForm,
    errors: BalanceErrors,
) -> Result<Html<String>, Error> {
    // One transaction, so that every query sees the same data (0008).
    let mut tx = state.pool.begin().await?;
    let account = accounts::repo::get(&mut tx, id).await?;
    let ledger = repo::load(&mut tx).await?.remove(&id).unwrap_or_default();
    drop(tx);

    let rows = ledger.balances.iter().enumerate().rev();
    render(&Page {
        account,
        current: ledger.current(),
        rows: rows
            .map(|(index, balance)| Row {
                balance: balance.clone(),
                check: ledger.check(index),
            })
            .collect(),
        today: Local::now().date_naive(),
        form,
        errors,
    })
}
