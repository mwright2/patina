use std::collections::HashMap;

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};

use crate::kernel::{ImportId, Money, Name, TransactionId};

/// The kind of file a statement came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    /// Also QFX and QBO.
    Ofx,
}

impl Format {
    /// How every key from this format starts. Stored, so it must not change.
    pub const fn key_prefix(self) -> &'static str {
        match self {
            Format::Csv => "csv|",
            Format::Ofx => "ofx|",
        }
    }
}

/// One transaction read from a bank file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementRow {
    /// Line number in the file, for messages.
    pub line: u64,
    pub date: NaiveDate,
    pub amount: Money,
    pub payee: String,
    /// The bank's own text, kept unchanged.
    pub description: String,
    /// Identifies the row when a later file contains it again (0012).
    pub key: String,
}

/// What the account held when the file was made, without pending transactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatementBalance {
    /// As the bank wrote it, without a time zone.
    pub as_of: NaiveDateTime,
    pub amount: Money,
}

/// The rows of one bank file. Every key is unique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    format: Format,
    rows: Vec<StatementRow>,
    balance: Option<StatementBalance>,
}

impl Statement {
    /// Completes each key with the format's prefix and a number: of the rows
    /// that share a key, the first gets `|1`, the next `|2`.
    pub fn new(format: Format, mut rows: Vec<StatementRow>) -> Self {
        let mut seen: HashMap<String, u32> = HashMap::new();
        for row in &mut rows {
            let count = seen.entry(row.key.clone()).or_default();
            *count += 1;
            row.key = format!("{}{}|{count}", format.key_prefix(), row.key);
        }
        Statement {
            format,
            rows,
            balance: None,
        }
    }

    pub fn with_balance(self, balance: Option<StatementBalance>) -> Self {
        Statement { balance, ..self }
    }

    pub fn balance(&self) -> Option<StatementBalance> {
        self.balance
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn rows(&self) -> &[StatementRow] {
        &self.rows
    }
}

/// What saving a statement did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportSummary {
    /// `None` if the file had nothing new, because then nothing is recorded.
    pub import_id: Option<ImportId>,
    pub imported: Vec<TransactionId>,
    /// How many of those a rule gave a category (0019).
    pub categorized: usize,
    /// Whether the file had a balance that wasn't saved before (0022).
    pub saved_balance: bool,
    /// Rows skipped because they were imported before.
    pub duplicates: Vec<StatementRow>,
}

/// A past import, which can be undone (0017).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub id: ImportId,
    pub account: Name,
    /// `None` if this stands for everything imported into the account before
    /// imports were recorded.
    pub imported_at: Option<DateTime<Local>>,
    pub file_name: Option<String>,
    /// How many transactions it added.
    pub added: i64,
    /// How many of those still exist.
    pub remaining: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str) -> StatementRow {
        StatementRow {
            line: 2,
            date: NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
            amount: Money::from_cents(-450),
            payee: "Cafe".to_owned(),
            description: "CAFE".to_owned(),
            key: key.to_owned(),
        }
    }

    #[test]
    fn numbers_rows_that_share_a_key() {
        let statement = Statement::new(Format::Csv, vec![row("cafe"), row("grocer"), row("cafe")]);
        let keys: Vec<&str> = statement.rows().iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["csv|cafe|1", "csv|grocer|1", "csv|cafe|2"]);
    }
}
