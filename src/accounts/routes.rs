use askama::Template;
use axum::{
    Form, Router,
    extract::State,
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use chrono::{Local, NaiveDate};
use serde::Deserialize;

use super::{
    model::{Account, AccountKind, NewAccount},
    repo,
};
use crate::{
    balances::{self, Current},
    db,
    kernel::{Money, Name},
    web::{AppState, Error, render},
};

pub fn router() -> Router<AppState> {
    Router::new().route("/accounts", get(list).post(create))
}

/// The add form exactly as typed, so a rejected one can be shown again.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AccountForm {
    name: String,
    kind: String,
}

/// What to say next to each field.
#[derive(Debug, Default)]
struct AccountErrors {
    name: Option<&'static str>,
    kind: Option<&'static str>,
}

impl AccountForm {
    fn parse(&self) -> Result<NewAccount, AccountErrors> {
        match (Name::new(&self.name), self.kind.parse()) {
            (Some(name), Ok(kind)) => Ok(NewAccount { name, kind }),
            (name, kind) => Err(AccountErrors {
                name: name.is_none().then_some("Enter a name."),
                kind: kind.is_err().then_some("Choose a kind."),
            }),
        }
    }
}

struct Row {
    account: Account,
    /// `None` if there is no balance to start from.
    current: Option<Current>,
}

#[derive(Template)]
#[template(path = "accounts/list.html")]
struct ListPage {
    rows: Vec<Row>,
    today: NaiveDate,
    form: AccountForm,
    errors: AccountErrors,
}

impl ListPage {
    /// Of the accounts that have a balance.
    fn total(&self) -> Money {
        let currents = self.rows.iter().filter_map(|row| row.current.as_ref());
        currents.map(|current| current.amount).sum()
    }

    /// The accounts that the total leaves out.
    fn without_balance(&self) -> Vec<&str> {
        let rows = self.rows.iter().filter(|row| row.current.is_none());
        rows.map(|row| row.account.name.as_str()).collect()
    }
}

async fn list(State(state): State<AppState>) -> Result<Html<String>, Error> {
    list_page(&state, AccountForm::default(), AccountErrors::default()).await
}

async fn create(
    State(state): State<AppState>,
    Form(form): Form<AccountForm>,
) -> Result<Response, Error> {
    let errors = match form.parse() {
        Err(errors) => errors,
        Ok(new) => match insert(&state, &new).await {
            Ok(()) => return Ok(Redirect::to("/accounts").into_response()),
            Err(db::Error::Conflict(_)) => AccountErrors {
                name: Some("Another account already has this name."),
                ..Default::default()
            },
            Err(err) => return Err(err.into()),
        },
    };

    let page = list_page(&state, form, errors).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

async fn insert(state: &AppState, new: &NewAccount) -> Result<(), db::Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    repo::insert(&mut tx, new).await?;
    tx.commit().await?;
    Ok(())
}

async fn list_page(
    state: &AppState,
    form: AccountForm,
    errors: AccountErrors,
) -> Result<Html<String>, Error> {
    // One transaction, so that every query sees the same data (0008).
    let mut tx = state.pool.begin().await?;
    let accounts = repo::list_active(&mut tx).await?;
    let ledgers = balances::repo::load(&mut tx).await?;
    drop(tx);

    let rows = accounts.into_iter().map(|account| Row {
        current: ledgers.get(&account.id).and_then(|ledger| ledger.current()),
        account,
    });
    render(&ListPage {
        rows: rows.collect(),
        today: Local::now().date_naive(),
        form,
        errors,
    })
}
