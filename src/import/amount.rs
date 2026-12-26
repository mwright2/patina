use crate::kernel::{Money, money::ParseMoneyError};

/// Parses a bank's amount, such as `-$1,234.56`, by converting it to the one
/// plain format `Money` accepts (0002).
pub fn parse_amount(text: &str) -> Result<Money, ParseMoneyError> {
    let text = text.trim();
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let unsigned = unsigned.strip_prefix('$').unwrap_or(unsigned);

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

/// `1,234` and `12,345,678` are valid; `1,23` is not. Without this check a
/// decimal comma would turn 1.23 into 123.00.
fn has_valid_groups(whole: &str) -> bool {
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or("");
    (1..=3).contains(&first.len()) && groups.all(|group| group.len() == 3)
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
        ];

        for (input, expected) in cases {
            assert_eq!(parse_amount(input), Err(expected), "input: {input:?}");
        }
    }
}
