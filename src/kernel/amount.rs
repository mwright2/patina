use crate::kernel::{Money, money::ParseMoneyError};

/// Parses a bank's amount, such as `-$1,234.56`, by converting it to the one
/// plain format `Money` accepts (0002).
pub fn parse_amount(text: &str) -> Result<Money, ParseMoneyError> {
    let text = text.trim();
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let unsigned = drop_padding(unsigned.strip_prefix('$').unwrap_or(unsigned));

    if unsigned.is_empty() {
        return Err(ParseMoneyError::Empty);
    }
    if unsigned.starts_with('.') {
        return format!("{sign}0{unsigned}").parse();
    }

    let whole = unsigned.split('.').next().unwrap_or(unsigned);
    if whole.contains(',') {
        if !has_valid_groups(whole) {
            return Err(ParseMoneyError::InvalidFormat);
        }
        return format!("{sign}{}", unsigned.replace(',', "")).parse();
    }

    format!("{sign}{unsigned}").parse()
}

/// Turns `42.5000` into `42.50`, for banks that write four decimal places.
/// `42.5001` is left for `Money` to reject, and so is `1.000`, which could
/// mean one thousand.
fn drop_padding(unsigned: &str) -> &str {
    match unsigned.split_once('.') {
        Some((_, fraction)) if fraction.len() == 4 => {
            unsigned.strip_suffix("00").unwrap_or(unsigned)
        }
        _ => unsigned,
    }
}

/// `1,234` and `12,345,678` are valid; `1,23` is not. Without this check a
/// decimal comma would turn 1.23 into 123.00.
fn has_valid_groups(whole: &str) -> bool {
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or("");
    (1..=3).contains(&first.len()) && groups.all(|group| group.len() == 3)
}

/// One billion dollars. Without a limit, a typing mistake could overflow the
/// totals (0002) and leave a page that can't be opened to correct it.
const MAX_TYPED_AMOUNT: Money = Money::from_cents(100_000_000_000);

/// What is wrong with an amount typed in a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AmountError {
    #[error("Enter an amount, such as 1200 or $1,200.50.")]
    Invalid,
    #[error("A budget can't be negative.")]
    Negative,
    #[error("That amount is too large.")]
    TooLarge,
}

/// Parses an amount typed in a form.
pub fn parse_typed_amount(text: &str) -> Result<Money, AmountError> {
    let amount = parse_amount(text).map_err(|_| AmountError::Invalid)?;
    if amount > MAX_TYPED_AMOUNT || amount < -MAX_TYPED_AMOUNT {
        return Err(AmountError::TooLarge);
    }
    Ok(amount)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bank_formats() {
        let cases = [
            ("-12.50", -1_250),
            ("12.50", 1_250),
            ("+3.00", 300),
            (" -4.5 ", -450),
            ("-.50", -50),
            ("$1,234.56", 123_456),
            ("-$1,234.56", -123_456),
            ("12,345,678.90", 1_234_567_890),
            ("-42.5000", -4_250),
            ("1500.1000", 150_010),
            ("$1,234.5600", 123_456),
            (".5000", 50),
        ];

        for (input, cents) in cases {
            assert_eq!(
                parse_amount(input),
                Ok(Money::from_cents(cents)),
                "input: {input:?}"
            );
        }
    }

    #[test]
    fn rejects_anything_ambiguous() {
        use ParseMoneyError::*;
        let cases = [
            ("", Empty),
            ("-", Empty),
            (".", InvalidFormat),
            ("1,23", InvalidFormat),
            ("1234,567", InvalidFormat),
            (",123", InvalidFormat),
            ("1.234,56", InvalidFormat),
            ("--5.00", InvalidFormat),
            ("(12.30)", InvalidFormat),
            ("12.345", TooManyDecimals),
            ("12.3456", TooManyDecimals),
            ("1.000", TooManyDecimals),
            ("12.xé00", InvalidFormat),
        ];

        for (input, expected) in cases {
            assert_eq!(parse_amount(input), Err(expected), "input: {input:?}");
        }
    }
}
