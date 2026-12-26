use askama::Template;
use axum::{
    Router,
    body::Bytes,
    extract::{Multipart, Path, State, multipart::MultipartError},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::get,
};

use super::{
    file::{self, ParseError, RowError},
    model::{ImportSummary, Statement},
    repo::{self, ImportError},
};

use crate::{
    accounts::{self, Account},
    db,
    kernel::{AccountId, YearMonth},
    transactions::repo::SaveError,
    web::{AppState, Error, render},
};

/// How many bad rows to list. A file in the wrong format has nothing else.
const MAX_ROWS_SHOWN: usize = 20;

pub fn router() -> Router<AppState> {
    Router::new().route("/accounts/{id}/import", get(form).post(upload))
}

/// Why nothing was imported, worded to follow "Nothing was imported:".
#[derive(Debug, thiserror::Error)]
enum Rejection {
    #[error("no file was chosen, or it is empty")]
    NoFile,
    #[error("the file is larger than 2 MB")]
    TooLarge,
    #[error("the upload was interrupted")]
    Interrupted,
    #[error("this account is archived")]
    Archived,
    #[error(
        "this account was filled from another type of file, \
         so its transactions would be added twice"
    )]
    OtherFormat,
    #[error(transparent)]
    Parse(#[from] ParseError),
}

impl From<MultipartError> for Rejection {
    fn from(err: MultipartError) -> Self {
        if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Rejection::TooLarge
        } else {
            Rejection::Interrupted
        }
    }
}

impl Rejection {
    fn bad_rows(&self) -> &[RowError] {
        match self {
            Rejection::Parse(ParseError::BadRows(rows)) => rows,
            _ => &[],
        }
    }
}

#[derive(Template)]
#[template(path = "import/form.html")]
struct FormPage {
    account: Account,
    rejection: Option<Rejection>,
}

#[derive(Template)]
#[template(path = "import/result.html")]
struct ResultPage {
    account: Account,
    summary: ImportSummary,
    /// The newest month in the file.
    month: Option<YearMonth>,
}

async fn form(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Html<String>, Error> {
    let account = load_account(&state, AccountId::new(id)).await?;
    render(&FormPage {
        account,
        rejection: None,
    })
}

async fn upload(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    multipart: Multipart,
) -> Result<Response, Error> {
    let statement = read_statement(multipart).await;
    let account = load_account(&state, AccountId::new(id)).await?;

    let rejection = match statement {
        Err(rejection) => rejection,
        Ok(statement) => match save(&state, account.id, &statement).await {
            Ok(summary) => {
                let newest = statement.rows().iter().map(|row| row.date).max();
                let page = render(&ResultPage {
                    account,
                    summary,
                    month: newest.map(YearMonth::of),
                })?;
                return Ok(page.into_response());
            }
            Err(ImportError::OtherFormat) => Rejection::OtherFormat,
            Err(ImportError::Save(SaveError::Archived(_))) => Rejection::Archived,
            Err(ImportError::Save(SaveError::Db(err))) => return Err(err.into()),
        },
    };

    let page = render(&FormPage {
        account,
        rejection: Some(rejection),
    })?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

async fn read_statement(multipart: Multipart) -> Result<Statement, Rejection> {
    let file = read_file(multipart).await?;
    if file.is_empty() {
        return Err(Rejection::NoFile);
    }
    Ok(file::parse(&file)?)
}

/// The form's `file` field, or nothing if the form has none.
async fn read_file(mut multipart: Multipart) -> Result<Bytes, MultipartError> {
    while let Some(field) = multipart.next_field().await? {
        if field.name() == Some("file") {
            return field.bytes().await;
        }
    }
    Ok(Bytes::new())
}

async fn save(
    state: &AppState,
    id: AccountId,
    statement: &Statement,
) -> Result<ImportSummary, ImportError> {
    let mut tx = db::begin_write(&state.pool).await?;
    let summary = repo::save(&mut tx, id, statement).await?;
    tx.commit().await?;
    Ok(summary)
}

async fn load_account(state: &AppState, id: AccountId) -> Result<Account, Error> {
    let mut conn = state.pool.acquire().await?;
    Ok(accounts::repo::get(&mut conn, id).await?)
}
