//! Reads OFX, which banks also offer as QFX and QBO (0016).
//!
//! Version 1 is SGML, where a value has no end tag: `<NAME>GROCER`. Version 2
//! is XML. Splitting the text at each `<` reads both.

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

use super::{
    file::{ParseError, RowError, RowProblem, collapse_whitespace, decode, parse_date},
    model::{Format, Statement, StatementBalance, StatementRow},
};
use crate::kernel::amount::parse_amount;

pub fn is_ofx(bytes: &[u8]) -> bool {
    bytes.windows(5).any(|window| window == b"<OFX>")
}

/// Reads a whole file, or reports every transaction that could not be read.
pub fn parse(bytes: &[u8]) -> Result<Statement, ParseError> {
    let text = decode(bytes);

    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut account: Option<String> = None;
    let mut entry: Option<Entry> = None;
    let mut balance = BalanceEntry::default();
    let mut in_balance = false;
    let mut complete = false;

    for tag in tags(&text) {
        match (tag.name, &mut entry) {
            ("STMTTRN", None) => {
                entry = Some(Entry {
                    line: tag.line,
                    ..Entry::default()
                });
            }
            ("STMTTRN", Some(_)) => return Err(ParseError::CutOff),
            ("/STMTTRN", _) => {
                let done = entry.take().ok_or(ParseError::CutOff)?;
                let line = done.line;
                match done.into_row() {
                    Ok(row) => rows.push(row),
                    Err(problem) => errors.push(RowError { line, problem }),
                }
            }
            (name, Some(entry)) => entry.set(name, tag.value),
            ("CURDEF", None) if tag.value != "USD" => {
                return Err(ParseError::Currency(tag.value));
            }
            ("ACCTID", None) => match &account {
                Some(first) if *first != tag.value => return Err(ParseError::SeveralAccounts),
                _ => account = Some(tag.value),
            },
            // AVAILBAL has the same tags, but pending amounts are taken off it.
            ("LEDGERBAL", None) => in_balance = true,
            ("/LEDGERBAL", None) => in_balance = false,
            ("BALAMT", None) if in_balance => balance.amount = tag.value,
            ("DTASOF", None) if in_balance => balance.as_of = tag.value,
            ("/OFX", None) => complete = true,
            _ => {}
        }
    }

    if !complete {
        return Err(ParseError::CutOff);
    }
    if !errors.is_empty() {
        return Err(ParseError::BadRows(errors));
    }
    Ok(Statement::new(Format::Ofx, rows).with_balance(balance.read()))
}

struct Tag<'a> {
    line: u64,
    /// End tags keep their slash: `/STMTTRN`.
    name: &'a str,
    value: String,
}

fn tags(text: &str) -> impl Iterator<Item = Tag<'_>> {
    let mut next_line = 1;
    text.split('<').filter_map(move |piece| {
        let line = next_line;
        next_line += piece.matches('\n').count() as u64;
        let (name, value) = piece.split_once('>')?;
        Some(Tag {
            line,
            name,
            value: unescape(value.trim()),
        })
    })
}

/// Leaves a bare `&` alone, because banks often forget to escape it.
fn unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&") // Last, so that "&amp;lt;" becomes "&lt;".
}

/// A transaction's fields as text. A missing one is empty.
#[derive(Debug, Default)]
struct Entry {
    line: u64,
    posted: String,
    amount: String,
    id: String,
    name: String,
    memo: String,
    other_currency: bool,
}

impl Entry {
    fn set(&mut self, tag: &str, value: String) {
        match tag {
            "DTPOSTED" => self.posted = value,
            "TRNAMT" => self.amount = value,
            "FITID" => self.id = value,
            "NAME" => self.name = value,
            "MEMO" => self.memo = value,
            "CURRENCY" => self.other_currency = true,
            _ => {}
        }
    }

    fn into_row(self) -> Result<StatementRow, RowProblem> {
        if self.id.is_empty() {
            return Err(RowProblem::MissingId);
        }
        if self.other_currency {
            return Err(RowProblem::OtherCurrency);
        }
        let date = read_date(&self.posted)?;
        let amount = parse_amount(&self.amount).map_err(|source| RowProblem::Amount {
            text: self.amount,
            source,
        })?;

        let payee = if self.name.is_empty() {
            &self.memo
        } else {
            &self.name
        };
        Ok(StatementRow {
            line: self.line,
            date,
            amount,
            payee: collapse_whitespace(payee),
            description: format!("{} {}", self.name, self.memo).trim().to_owned(),
            key: format!("{}|{date}|{}", self.id, amount.cents()),
        })
    }
}

/// The balance's fields as text. A missing one is empty.
#[derive(Debug, Default)]
struct BalanceEntry {
    as_of: String,
    amount: String,
}

impl BalanceEntry {
    /// `None` if there is no balance, or none that can be read. That is no reason
    /// to refuse the transactions.
    fn read(&self) -> Option<StatementBalance> {
        Some(StatementBalance {
            as_of: read_moment(&self.as_of)?,
            amount: parse_amount(&self.amount).ok()?,
        })
    }
}

/// `20261226213449.093`, or only a date, which then means its first moment.
/// Like `read_date`, it ignores a time zone.
fn read_moment(text: &str) -> Option<NaiveDateTime> {
    let date = read_date(text).ok()?;
    let time = text
        .get(8..14)
        .and_then(|time| NaiveTime::parse_from_str(time, "%H%M%S").ok())
        .unwrap_or(NaiveTime::MIN);
    Some(date.and_time(time))
}

/// `20261130`, often followed by a time and zone: `20261130120000.000[-6:CST]`.
/// Only the date is used, exactly as the bank wrote it.
fn read_date(text: &str) -> Result<NaiveDate, RowProblem> {
    match text.get(..8) {
        Some(date) if date.bytes().all(|b| b.is_ascii_digit()) => parse_date(date, "%Y%m%d"),
        _ => Err(RowProblem::Date(text.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{Money, money::ParseMoneyError};

    const COFFEE: &str =
        "<STMTTRN>\n<DTPOSTED>20261130\n<TRNAMT>-4.50\n<FITID>7\n<NAME>CAFE\n</STMTTRN>\n";

    fn file(transactions: &str) -> String {
        format!(
            "OFXHEADER:100\n\n<OFX>\n<CURDEF>USD\n<ACCTID>000\n<BANKTRANLIST>\n\
             {transactions}</BANKTRANLIST>\n</OFX>\n"
        )
    }

    fn parse_text(text: &str) -> Result<Statement, ParseError> {
        parse(text.as_bytes())
    }

    fn payees(text: &str) -> Vec<String> {
        let statement = parse_text(text).unwrap();
        statement
            .rows()
            .iter()
            .map(|row| row.payee.clone())
            .collect()
    }

    #[test]
    fn reads_a_transaction() {
        let statement = parse_text(&file(
            "<STMTTRN>\n<TRNTYPE>DEBIT\n<DTPOSTED>20261130235959.000[-6:CST]\n\
             <TRNAMT>-42.5000\n<FITID>A1\n<NAME>FAKE  GROCER\n<MEMO>CARD 0000\n</STMTTRN>\n",
        ))
        .unwrap();

        assert_eq!(
            statement.rows(),
            [StatementRow {
                line: 7,
                date: NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
                amount: Money::from_cents(-4_250),
                payee: "FAKE GROCER".to_owned(),
                description: "FAKE  GROCER CARD 0000".to_owned(),
                key: "ofx|A1|2026-11-30|-4250|1".to_owned(),
            }]
        );
    }

    #[test]
    fn reads_end_tags_and_single_line_files() {
        let xml = file(
            "<STMTTRN><DTPOSTED>20261130</DTPOSTED><TRNAMT>-4.50</TRNAMT>\
             <FITID>7</FITID><NAME>CAFE</NAME></STMTTRN>",
        );
        assert_eq!(parse_text(&xml).unwrap().rows()[0].payee, "CAFE");

        let one_line = file(COFFEE).replace('\n', "");
        assert_eq!(parse_text(&one_line).unwrap().rows()[0].payee, "CAFE");
    }

    #[test]
    fn reads_the_ledger_balance_and_not_the_available_one() {
        let with = |balance: &str| {
            let text = file(COFFEE).replace("</OFX>", &format!("{balance}</OFX>"));
            let statement = parse_text(&text).unwrap();
            assert_eq!(statement.rows().len(), 1);
            statement
                .balance()
                .map(|b| (b.as_of.to_string(), b.amount.cents()))
        };

        let both = "<LEDGERBAL>\n\t<BALAMT>2000.50\n\t<DTASOF>20261226213449.093\n</LEDGERBAL>\n\
             <AVAILBAL>\n\t<BALAMT>1850.50\n\t<DTASOF>20261226213449.093\n</AVAILBAL>\n";
        let expected = ("2026-12-26 21:34:49".to_owned(), 200_050);
        assert_eq!(with(both), Some(expected));

        let date_only = "<LEDGERBAL><BALAMT>-12.00<DTASOF>20261226</LEDGERBAL>";
        let expected = ("2026-12-26 00:00:00".to_owned(), -1_200);
        assert_eq!(with(date_only), Some(expected));

        for unreadable in [
            "",
            "<LEDGERBAL><BALAMT>12.00</LEDGERBAL>",
            "<LEDGERBAL><BALAMT>lots<DTASOF>20261226</LEDGERBAL>",
            "<AVAILBAL><BALAMT>12.00<DTASOF>20261226</AVAILBAL>",
        ] {
            assert_eq!(with(unreadable), None, "{unreadable}");
        }
    }

    #[test]
    fn reads_escaped_and_bare_ampersands() {
        for (name, expected) in [
            ("A &amp; B", "A & B"),
            ("A & B", "A & B"),
            ("A &amp;lt; B", "A &lt; B"),
        ] {
            assert_eq!(payees(&file(&COFFEE.replace("CAFE", name))), [expected]);
        }
    }

    #[test]
    fn uses_the_memo_when_there_is_no_name() {
        assert_eq!(payees(&file(&COFFEE.replace("<NAME>", "<MEMO>"))), ["CAFE"]);
    }

    #[test]
    fn reports_every_bad_transaction_with_its_line() {
        use RowProblem::*;
        let transactions = [
            COFFEE.replace("20261130", "2026113"),
            COFFEE.to_owned(),
            COFFEE.replace("-4.50", "-4.505"),
            COFFEE.replace("<FITID>7", "<FITID>"),
            COFFEE.replace("<NAME>", "<CURRENCY><CURSYM>EUR</CURRENCY><NAME>"),
        ];

        let errors = match parse_text(&file(&transactions.concat())) {
            Err(ParseError::BadRows(errors)) => errors,
            other => panic!("expected bad rows, got {other:?}"),
        };
        let expected = [
            (7, Date("2026113".to_owned())),
            (
                19,
                Amount {
                    text: "-4.505".to_owned(),
                    source: ParseMoneyError::TooManyDecimals,
                },
            ),
            (25, MissingId),
            (31, OtherCurrency),
        ];
        assert_eq!(
            errors,
            expected.map(|(line, problem)| RowError { line, problem })
        );
    }

    #[test]
    fn rejects_other_currencies_and_several_accounts() {
        let err = parse_text(&file(COFFEE).replace("USD", "CAD")).unwrap_err();
        assert!(
            matches!(&err, ParseError::Currency(code) if code == "CAD"),
            "{err:?}"
        );

        let two = file(COFFEE).replace("</OFX>", "<ACCTID>111\n</OFX>");
        let err = parse_text(&two).unwrap_err();
        assert!(matches!(err, ParseError::SeveralAccounts), "{err:?}");
    }

    #[test]
    fn ignores_the_other_account_of_a_transfer() {
        let transfer = COFFEE.replace("<NAME>", "<BANKACCTTO><ACCTID>111</BANKACCTTO><NAME>");
        assert_eq!(payees(&file(&transfer)), ["CAFE"]);
    }

    #[test]
    fn rejects_files_that_are_cut_off() {
        let whole = file(COFFEE);
        for end in ["</OFX>", "</STMTTRN>", "<NAME>"] {
            let cut = &whole[..whole.find(end).unwrap()];
            let err = parse_text(cut).unwrap_err();
            assert!(matches!(err, ParseError::CutOff), "{end}: {err:?}");
        }

        let unclosed = file(&format!("{}{COFFEE}", COFFEE.replace("</STMTTRN>", "")));
        let err = parse_text(&unclosed).unwrap_err();
        assert!(matches!(err, ParseError::CutOff), "{err:?}");
    }
}
