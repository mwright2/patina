use askama::Template;
use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};

use crate::db;

/// What a handler returns when it can't produce its page.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not found")]
    NotFound,
    #[error("refused a request from another website")]
    Forbidden,
    #[error("conflicts with another record")]
    Conflict,
    #[error("internal error")]
    Internal(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl From<db::Error> for Error {
    fn from(err: db::Error) -> Self {
        match err {
            db::Error::NotFound => Error::NotFound,
            db::Error::Conflict(_) => Error::Conflict,
            db::Error::Corrupt(_) | db::Error::Database(_) => Error::Internal(err.into()),
        }
    }
}

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        db::Error::from(err).into()
    }
}

impl From<askama::Error> for Error {
    fn from(err: askama::Error) -> Self {
        Error::Internal(err.into())
    }
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage {
    title: &'static str,
    message: &'static str,
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, title, message) = match &self {
            Error::NotFound => (
                StatusCode::NOT_FOUND,
                "Not found",
                "There is nothing at this address.",
            ),
            Error::Forbidden => {
                tracing::warn!("{self}");
                (
                    StatusCode::FORBIDDEN,
                    "Request refused",
                    "Patina only accepts requests from its own pages, \
                     opened at localhost or 127.0.0.1.",
                )
            }
            Error::Conflict => (
                StatusCode::CONFLICT,
                "Not saved",
                "Another record already has that name.",
            ),
            Error::Internal(err) => {
                tracing::error!(
                    error = err.as_ref() as &dyn std::error::Error,
                    "request failed"
                );
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Something went wrong",
                    "Patina could not finish that. The details are in its log.",
                )
            }
        };

        match (ErrorPage { title, message }).render() {
            Ok(html) => (status, Html(html)).into_response(),
            Err(_) => (status, message).into_response(),
        }
    }
}

/// Renders a page, so a handler can write `render(&page)?`.
pub fn render(page: &impl Template) -> Result<Html<String>, Error> {
    Ok(Html(page.render()?))
}
