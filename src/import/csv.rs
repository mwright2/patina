use std::borrow::Cow;

use ::csv::{Reader, StringRecord};
use chrono::{Datelike, NaiveDate};
use encoding_rs::WINDOWS_1252;

use super::{
    amount::parse_amount,
    model::{Statement, StatementRow},
};
use crate::kernel::{Money, money::ParseMoneyError};

/// Which columns a bank's CSV uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CsvFormat {
    pub account: &'static str,
    pub date: &'static str,
    /// In chrono's `strftime` syntax.
    pub date_format: &'static str,
    pub payee: &'static str,
    pub description: &'static str,
    /// Money out, written with a minus sign.
    pub debit: &'static str,
    /// Money in, written without one.
    pub credit: &'static str,
}

pub const BANK_NAME: CsvFormat = CsvFormat {
    account: "Account",
    date: "Posted Date",
    date_format: "%m/%d/%Y",
    payee: "Description",
    description: "Long Description",
    debit: "Debit",
    credit: "Credit",
};

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("the file has no {0:?} column")]
    MissingColumn(&'static str),
    #[error("the file has transactions from more than one account")]
    SeveralAccounts,
    #[error("{} rows could not be read", .0.len())]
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
}

/// Reads a whole file, or reports every row that could not be read.
pub fn parse(bytes: &[u8], format: &CsvFormat) -> Result<Statement, ParseError> {
    let text = decode(bytes);
    let mut reader = ::csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(text.as_bytes());
    let columns = Columns::find(&mut reader, format)?;

    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut account: Option<String> = None;

    for record in reader.records() {
        let record = record?;
        let line = record.position().map_or(0, |p| p.line());

        match columns.read_row(&record, line, format) {
            Ok(row) => rows.push(row),
            Err(problem) => {
                errors.push(RowError { line, problem });
                continue;
            }
        }

        let row_account = &record[columns.account];
        match &account {
            None => account = Some(row_account.to_owned()),
            Some(first) if first != row_account => return Err(ParseError::SeveralAccounts),
            Some(_) => {}
        }
    }

    if !errors.is_empty() {
        return Err(ParseError::BadRows(errors));
    }
    Ok(Statement::new(rows))
}

/// Banks send UTF-8 or Windows-1252, without saying which. Line endings become
/// `\n` because the csv crate's line numbers are one too low with `\r\n`.
fn decode(bytes: &[u8]) -> String {
    let text = match str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => WINDOWS_1252.decode(bytes).0,
    };
    text.replace("\r\n", "\n")
}

/// Where each column is in this file.
struct Columns {
    count: usize,
    account: usize,
    date: usize,
    payee: usize,
    description: usize,
    debit: usize,
    credit: usize,
}

impl Columns {
    fn find(reader: &mut Reader<&[u8]>, format: &CsvFormat) -> Result<Self, ParseError> {
        let headers = reader.headers()?;
        let position = |name: &'static str| {
            headers
                .iter()
                .position(|header| header.trim() == name)
                .ok_or(ParseError::MissingColumn(name))
        };

        Ok(Columns {
            count: headers.len(),
            account: position(format.account)?,
            date: position(format.date)?,
            payee: position(format.payee)?,
            description: position(format.description)?,
            debit: position(format.debit)?,
            credit: position(format.credit)?,
        })
    }

    fn read_row(
        &self,
        record: &StringRecord,
        line: u64,
        format: &CsvFormat,
    ) -> Result<StatementRow, RowProblem> {
        if record.len() != self.count {
            return Err(RowProblem::ColumnCount {
                expected: self.count,
                found: record.len(),
            });
        }

        let date = parse_date(&record[self.date], format.date_format)?;
        let amount = read_amount(&record[self.debit], &record[self.credit])?;
        let payee = &record[self.payee];

        Ok(StatementRow {
            line,
            date,
            amount,
            payee: collapse_whitespace(payee),
            description: record[self.description].to_owned(),
            key: format!("csv|{date}|{}|{payee}", amount.cents()),
        })
    }
}

fn parse_date(text: &str, format: &str) -> Result<NaiveDate, RowProblem> {
    NaiveDate::parse_from_str(text.trim(), format)
        .ok()
        // %Y reads "26" as the year 26.
        .filter(|date| date.year() >= 1900)
        .ok_or_else(|| RowProblem::Date(text.to_owned()))
}

fn read_amount(debit: &str, credit: &str) -> Result<Money, RowProblem> {
    let (text, is_debit) = match (debit.trim(), credit.trim()) {
        (debit, "") if !debit.is_empty() => (debit, true),
        ("", credit) if !credit.is_empty() => (credit, false),
        _ => return Err(RowProblem::DebitOrCredit),
    };

    let amount = parse_amount(text).map_err(|source| RowProblem::Amount {
        text: text.to_owned(),
        source,
    })?;

    let wrong_sign = if is_debit {
        amount > Money::ZERO
    } else {
        amount < Money::ZERO
    };
    if wrong_sign {
        return Err(RowProblem::Sign(text.to_owned()));
    }
    Ok(amount)
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = r#""Account","Transaction Date","Posted Date","No.","Description","Debit","Credit","Long Description""#;

    fn parse_rows(rows: &[&str]) -> Result<Statement, ParseError> {
        let file = format!("{HEADER}\r\n{}\r\n", rows.join("\r\n"));
        parse(file.as_bytes(), &BANK_NAME)
    }

    fn row_errors(rows: &[&str]) -> Vec<RowError> {
        match parse_rows(rows) {
            Err(ParseError::BadRows(errors)) => errors,
            other => panic!("expected bad rows, got {other:?}"),
        }
    }

    #[test]
    fn reads_debits_and_credits() {
        let statement = parse_rows(&[
            r#""Checking","11/27/2026","11/30/2026","","FAKE  GROCER 12","-42.50","","FAKE GROCER 12 SPRINGFIELD""#,
            r#""Checking","12/01/2026","12/01/2026","","PAYROLL","","1,500.00","ACME PAYROLL""#,
        ])
        .unwrap();

        assert_eq!(
            statement.rows()[0],
            StatementRow {
                line: 2,
                date: NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
                amount: Money::from_cents(-4_250),
                payee: "FAKE GROCER 12".to_owned(),
                description: "FAKE GROCER 12 SPRINGFIELD".to_owned(),
                key: "csv|2026-11-30|-4250|FAKE  GROCER 12|1".to_owned(),
            }
        );
        assert_eq!(statement.rows()[1].line, 3);
        assert_eq!(statement.rows()[1].amount, Money::from_cents(150_000));
    }

    #[test]
    fn reports_every_bad_row_with_its_line() {
        use RowProblem::*;
        let errors = row_errors(&[
            r#""Checking","","12/01/26","","A","-1.00","","A""#,
            r#""Checking","","12/01/2026","","GOOD","-1.00","","GOOD""#,
            r#""Checking","","12/01/2026","","B","-1,00","","B""#,
            r#""Checking","","12/01/2026","","C","","","C""#,
            r#""Checking","","12/01/2026","","D","-1.00","1.00","D""#,
            r#""Checking","","12/01/2026","","E","1.00","","E""#,
            r#""Checking","12/01/2026""#,
        ]);

        let expected = [
            (2, Date("12/01/26".to_owned())),
            (
                4,
                Amount {
                    text: "-1,00".to_owned(),
                    source: ParseMoneyError::InvalidFormat,
                },
            ),
            (5, DebitOrCredit),
            (6, DebitOrCredit),
            (7, Sign("1.00".to_owned())),
            (
                8,
                ColumnCount {
                    expected: 8,
                    found: 2,
                },
            ),
        ];
        assert_eq!(
            errors,
            expected.map(|(line, problem)| RowError { line, problem })
        );
    }

    #[test]
    fn rejects_files_from_several_accounts() {
        let err = parse_rows(&[
            r#""Checking","","12/01/2026","","A","-1.00","","A""#,
            r#""Savings","","12/01/2026","","B","-1.00","","B""#,
        ])
        .unwrap_err();
        assert!(matches!(err, ParseError::SeveralAccounts), "{err:?}");
    }

    #[test]
    fn rejects_files_with_other_columns() {
        for file in ["", "Date,Amount\r\n12/01/2026,-1.00\r\n"] {
            let err = parse(file.as_bytes(), &BANK_NAME).unwrap_err();
            assert!(
                matches!(err, ParseError::MissingColumn("Account")),
                "{err:?}"
            );
        }
    }

    #[test]
    fn reads_byte_order_marks_and_windows_1252() {
        let row = r#""Checking","","12/01/2026","","CAFE","-1.00","","CAFE""#;

        let with_bom = format!("\u{feff}{HEADER}\r\n{row}\r\n");
        assert_eq!(
            parse(with_bom.as_bytes(), &BANK_NAME).unwrap().rows().len(),
            1
        );

        let mut bytes = format!("{HEADER}\r\n{}\r\n", row.replace("CAFE", "CAF#")).into_bytes();
        for byte in bytes.iter_mut().filter(|byte| **byte == b'#') {
            *byte = 0xE9; // é in Windows-1252, invalid in UTF-8
        }
        assert_eq!(parse(&bytes, &BANK_NAME).unwrap().rows()[0].payee, "CAFé");
    }
}
