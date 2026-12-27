use askama::Template;
use axum::{
    Router,
    body::Bytes,
    extract::{Multipart, Path, State, multipart::MultipartError},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};

use chrono::{Local, NaiveDate, NaiveDateTime};

use super::{
    file::{self, ParseError, RowError},
    model::{Import, ImportSummary, Statement, StatementBalance},
    repo::{self, ImportError},
};

use crate::{
    accounts::{self, Account},
    balances::{self, Current},
    db,
    kernel::{AccountId, ImportId, Money, YearMonth},
    transactions::repo::SaveError,
    web::{AppState, Error, render},
};

/// How many bad rows to list. A file in the wrong format has nothing else.
const MAX_ROWS_SHOWN: usize = 20;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/accounts/{id}/import", get(form).post(upload))
        .route("/imports", get(list))
        .route("/imports/{id}/undo", get(confirm_undo).post(undo))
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
    /// The balance in the file.
    balance: Option<StatementBalance>,
    /// The account's balance now.
    current: Option<Current>,
    today: NaiveDate,
}

#[derive(Template)]
#[template(path = "import/list.html")]
struct ListPage {
    imports: Vec<Import>,
}

#[derive(Template)]
#[template(path = "import/undo.html")]
struct UndoPage {
    import: Import,
    changed: i64,
    balance: Option<(NaiveDateTime, Money)>,
}

/// What the form sent, once the file has been read.
struct Upload {
    file_name: Option<String>,
    statement: Statement,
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
    let upload = read_upload(multipart).await;
    let account = load_account(&state, AccountId::new(id)).await?;

    let rejection = match upload {
        Err(rejection) => rejection,
        Ok(upload) => match save(&state, account.id, &upload).await {
            Ok(summary) => {
                let newest = upload.statement.rows().iter().map(|row| row.date).max();
                let mut tx = state.pool.begin().await?;
                let ledger = balances::repo::load(&mut tx).await?.remove(&account.id);
                drop(tx);
                let page = render(&ResultPage {
                    account,
                    summary,
                    month: newest.map(YearMonth::of),
                    balance: upload.statement.balance(),
                    current: ledger.and_then(|ledger| ledger.current()),
                    today: Local::now().date_naive(),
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

async fn read_upload(multipart: Multipart) -> Result<Upload, Rejection> {
    let (file_name, file) = read_file(multipart).await?;
    if file.is_empty() {
        return Err(Rejection::NoFile);
    }
    Ok(Upload {
        file_name,
        statement: file::parse(&file)?,
    })
}

/// The name and content of the form's `file` field, or nothing if the form
/// has none.
async fn read_file(mut multipart: Multipart) -> Result<(Option<String>, Bytes), MultipartError> {
    while let Some(field) = multipart.next_field().await? {
        if field.name() == Some("file") {
            let name = field
                .file_name()
                .filter(|name| !name.is_empty())
                .map(str::to_owned);
            return Ok((name, field.bytes().await?));
        }
    }
    Ok((None, Bytes::new()))
}

async fn save(
    state: &AppState,
    id: AccountId,
    upload: &Upload,
) -> Result<ImportSummary, ImportError> {
    let mut tx = db::begin_write(&state.pool).await?;
    let summary = repo::save(&mut tx, id, &upload.statement, upload.file_name.as_deref()).await?;
    tx.commit().await?;
    Ok(summary)
}

async fn list(State(state): State<AppState>) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    let imports = repo::list(&mut conn).await?;
    render(&ListPage { imports })
}

async fn confirm_undo(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Html<String>, Error> {
    let id = ImportId::new(id);
    let mut conn = state.pool.acquire().await?;
    let import = repo::get(&mut conn, id).await?;
    let changed = repo::count_changed(&mut conn, id).await?;
    let balance = balances::repo::of_import(&mut conn, id).await?;
    render(&UndoPage {
        import,
        changed,
        balance,
    })
}

async fn undo(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Redirect, Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    repo::undo(&mut tx, ImportId::new(id)).await?;
    tx.commit().await?;
    Ok(Redirect::to("/imports"))
}

async fn load_account(state: &AppState, id: AccountId) -> Result<Account, Error> {
    let mut conn = state.pool.acquire().await?;
    Ok(accounts::repo::get(&mut conn, id).await?)
}
