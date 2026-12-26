use askama::Template;
use axum::{
    Form, Router,
    extract::State,
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use serde::Deserialize;

use super::{
    model::{Account, AccountKind, NewAccount},
    repo,
};
use crate::{
    db,
    kernel::Name,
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

#[derive(Template)]
#[template(path = "accounts/list.html")]
struct ListPage {
    accounts: Vec<Account>,
    form: AccountForm,
    errors: AccountErrors,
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
    let mut conn = state.pool.acquire().await?;
    let accounts = repo::list_active(&mut conn).await?;
    render(&ListPage {
        accounts,
        form,
        errors,
    })
}
