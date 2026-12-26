use std::collections::HashMap;

use chrono::NaiveDate;

use crate::kernel::{Money, TransactionId};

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
    rows: Vec<StatementRow>,
}

impl Statement {
    /// Numbers rows that share a key: the first gets `|1`, the next `|2`.
    pub fn new(mut rows: Vec<StatementRow>) -> Self {
        let mut seen: HashMap<String, u32> = HashMap::new();
        for row in &mut rows {
            let count = seen.entry(row.key.clone()).or_default();
            *count += 1;
            row.key = format!("{}|{count}", row.key);
        }
        Statement { rows }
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
        let statement = Statement::new(vec![row("cafe"), row("grocer"), row("cafe")]);
        let keys: Vec<&str> = statement.rows().iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["cafe|1", "grocer|1", "cafe|2"]);
    }
}
