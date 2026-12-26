use std::collections::HashMap;

use chrono::NaiveDate;

use crate::kernel::{Money, TransactionId};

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

/// The rows of one bank file. Every key is unique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    format: Format,
    rows: Vec<StatementRow>,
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
        Statement { format, rows }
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
    pub imported: Vec<TransactionId>,
    /// Rows skipped because they were imported before.
    pub duplicates: Vec<StatementRow>,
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
