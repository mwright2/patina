//! What every bank file format shares, and choosing the right parser (0016).

use std::borrow::Cow;

use chrono::{Datelike, NaiveDate};
use encoding_rs::WINDOWS_1252;

use super::{csv, model::Statement, ofx};
use crate::kernel::money::ParseMoneyError;

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("the file has no {0:?} column")]
    MissingColumn(&'static str),
    #[error("the file has transactions from more than one account")]
    SeveralAccounts,
    #[error("the file is in {0:?}, not USD")]
    Currency(String),
    #[error("the file is damaged or cut off")]
    CutOff,
    #[error("some rows could not be read")]
    BadRows(Vec<RowError>),
    #[error("the file is not valid CSV")]
    Csv(#[from] ::csv::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {problem}")]
pub struct RowError {
    pub line: u64,
    pub problem: RowProblem,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RowProblem {
    #[error("expected {expected} columns, found {found}")]
    ColumnCount { expected: usize, found: usize },
    #[error("invalid date {0:?}")]
    Date(String),
    #[error("invalid amount {text:?}: {source}")]
    Amount {
        text: String,
        source: ParseMoneyError,
    },
    #[error("needs either a debit or a credit")]
    DebitOrCredit,
    #[error("amount {0:?} has the wrong sign for its column")]
    Sign(String),
    #[error("transaction has no FITID")]
    MissingId,
    #[error("transaction is in another currency")]
    OtherCurrency,
}

/// Reads a bank file of any supported format, going by its content.
pub fn parse(bytes: &[u8]) -> Result<Statement, ParseError> {
    if ofx::is_ofx(bytes) {
        ofx::parse(bytes)
    } else {
        csv::parse(bytes, &csv::BANK_NAME)
    }
}

/// Banks send UTF-8 or Windows-1252, without reliably saying which. Line
/// endings become `\n` because the csv crate's line numbers are one too low
/// with `\r\n`.
pub(super) fn decode(bytes: &[u8]) -> String {
    let text = match str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => WINDOWS_1252.decode(bytes).0,
    };
    text.replace("\r\n", "\n")
}

pub(super) fn parse_date(text: &str, format: &str) -> Result<NaiveDate, RowProblem> {
    NaiveDate::parse_from_str(text.trim(), format)
        .ok()
        // %Y reads "26" as the year 26.
        .filter(|date| date.year() >= 1900)
        .ok_or_else(|| RowProblem::Date(text.to_owned()))
}

pub(super) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::model::Format;

    #[test]
    fn chooses_the_parser_by_content() {
        let csv = include_bytes!("../../tests/fixtures/BANK_NAME.csv");
        assert_eq!(parse(csv).unwrap().format(), Format::Csv);

        let qfx = include_bytes!("../../tests/fixtures/BANK_NAME.qfx");
        assert_eq!(parse(qfx).unwrap().format(), Format::Ofx);
    }
}
