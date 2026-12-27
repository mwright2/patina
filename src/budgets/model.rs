use std::{collections::BTreeMap, iter::Sum};

use crate::kernel::{Money, YearMonth, amount::parse_amount};

/// Values that each hold until the next one. `None` ends the one before it.
pub type Changes = BTreeMap<YearMonth, Option<Money>>;

/// The last change up to a month, unless it is an end.
pub fn in_force(changes: &Changes, month: YearMonth) -> Option<(YearMonth, Money)> {
    let (&since, &value) = changes.range(..=month).next_back()?;
    Some((since, value?))
}

/// Which months a new amount is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applies {
    /// This month and later ones, until the next change.
    Onward,
    OneMonth,
}

/// Everything needed to work out one category's months. Nothing worked out from
/// it is stored, so a change to an old transaction can't leave it wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    pub amounts: Changes,
    /// These win over `amounts`, each for its own month only.
    pub one_month_amounts: BTreeMap<YearMonth, Option<Money>>,
    /// What is carried into the month where carrying over starts.
    pub carry_overs: Changes,
    /// Spent, or received for income, in each month that has transactions.
    pub actuals: BTreeMap<YearMonth, Money>,
}

impl History {
    /// `None` is no budget, which isn't the same as a budget of zero.
    pub fn budget(&self, month: YearMonth) -> Option<Money> {
        match self.one_month_amounts.get(&month) {
            Some(&amount) => amount,
            None => in_force(&self.amounts, month).map(|(_, amount)| amount),
        }
    }

    pub fn actual(&self, month: YearMonth) -> Money {
        self.actuals.get(&month).copied().unwrap_or(Money::ZERO)
    }

    /// The month carrying over started and its starting amount, if it is on.
    pub fn carry_over_start(&self, month: YearMonth) -> Option<(YearMonth, Money)> {
        in_force(&self.carry_overs, month)
    }

    /// What earlier months left over, or overspent if it is negative. `None` if
    /// the category doesn't carry over in this month.
    pub fn carried(&self, month: YearMonth) -> Option<Money> {
        let (mut at, mut carried) = self.carry_over_start(month)?;
        while at < month {
            carried += self.budget(at).unwrap_or(Money::ZERO) - self.actual(at);
            at = at.next();
        }
        Some(carried)
    }

    pub fn figures(&self, month: YearMonth) -> Figures {
        Figures {
            budget: self.budget(month),
            carried: self.carried(month),
            actual: self.actual(month),
        }
    }
}

/// One month of a category, or of several added together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Figures {
    pub budget: Option<Money>,
    pub carried: Option<Money>,
    /// Spent, or received for income.
    pub actual: Money,
}

impl Figures {
    pub const EMPTY: Figures = Figures {
        budget: None,
        carried: None,
        actual: Money::ZERO,
    };

    /// `None` if nothing was planned, so there is nothing to compare with.
    pub fn left(&self) -> Option<Money> {
        add(self.budget, self.carried).map(|available| available - self.actual)
    }

    /// Whether an archived category still matters in this month.
    pub fn has_something(&self) -> bool {
        self.budget.is_some()
            || self.actual != Money::ZERO
            || self.carried.is_some_and(|carried| carried != Money::ZERO)
    }
}

impl Sum for Figures {
    fn sum<I: Iterator<Item = Figures>>(iter: I) -> Figures {
        iter.fold(Figures::EMPTY, |a, b| Figures {
            budget: add(a.budget, b.budget),
            carried: add(a.carried, b.carried),
            actual: a.actual + b.actual,
        })
    }
}

/// `None` only if both are.
fn add(a: Option<Money>, b: Option<Money>) -> Option<Money> {
    match (a, b) {
        (None, None) => None,
        _ => Some(a.unwrap_or(Money::ZERO) + b.unwrap_or(Money::ZERO)),
    }
}

/// One billion dollars. Without a limit, a typing mistake could overflow the
/// totals (0002) and leave a page that can't be opened to correct it.
const MAX_AMOUNT: Money = Money::from_cents(100_000_000_000);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AmountError {
    #[error("Enter an amount, such as 1200 or $1,200.50.")]
    Invalid,
    #[error("A budget can't be negative.")]
    Negative,
    #[error("That amount is too large.")]
    TooLarge,
}

/// A budget as typed in a form. Blank means no budget.
pub fn parse_budget(text: &str) -> Result<Option<Money>, AmountError> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    match parse_limited(text)? {
        amount if amount < Money::ZERO => Err(AmountError::Negative),
        amount => Ok(Some(amount)),
    }
}

/// A starting amount as typed in a form. It can be negative, and blank is zero.
pub fn parse_starting_amount(text: &str) -> Result<Money, AmountError> {
    if text.trim().is_empty() {
        return Ok(Money::ZERO);
    }
    parse_limited(text)
}

fn parse_limited(text: &str) -> Result<Money, AmountError> {
    let amount = parse_amount(text).map_err(|_| AmountError::Invalid)?;
    if amount > MAX_AMOUNT || amount < -MAX_AMOUNT {
        return Err(AmountError::TooLarge);
    }
    Ok(amount)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ym(text: &str) -> YearMonth {
        text.parse().unwrap()
    }

    fn dollars(amount: i64) -> Money {
        Money::from_cents(amount * 100)
    }

    fn changes(list: &[(&str, Option<i64>)]) -> Changes {
        list.iter()
            .map(|&(month, amount)| (ym(month), amount.map(dollars)))
            .collect()
    }

    fn actuals(list: &[(&str, i64)]) -> BTreeMap<YearMonth, Money> {
        list.iter()
            .map(|&(month, amount)| (ym(month), dollars(amount)))
            .collect()
    }

    #[test]
    fn an_amount_holds_until_the_next_one() {
        let history = History {
            amounts: changes(&[
                ("2026-11", Some(100)),
                ("2027-02", Some(0)),
                ("2027-03", None),
            ]),
            one_month_amounts: changes(&[("2026-12", Some(500)), ("2027-04", Some(50))]),
            ..Default::default()
        };
        for (month, expected) in [
            ("2026-10", None),
            ("2026-11", Some(100)),
            ("2026-12", Some(500)),
            ("2027-01", Some(100)),
            ("2027-02", Some(0)),
            ("2027-03", None),
            ("2027-04", Some(50)),
            ("2027-05", None),
        ] {
            assert_eq!(history.budget(ym(month)), expected.map(dollars), "{month}");
        }
    }

    #[test]
    fn carries_over_what_is_left_and_what_is_overspent() {
        let history = History {
            amounts: changes(&[("2027-01", Some(100))]),
            carry_overs: changes(&[("2027-01", Some(0))]),
            actuals: actuals(&[("2027-02", 350)]),
            ..Default::default()
        };
        let left = |month| history.figures(ym(month)).left();
        assert_eq!(left("2027-01"), Some(dollars(100)));
        assert_eq!(left("2027-02"), Some(dollars(-150)));
        assert_eq!(left("2027-03"), Some(dollars(-50)));
    }

    #[test]
    fn carries_across_a_year_and_months_with_nothing_in_them() {
        let history = History {
            // No budget in December and January, and no transactions at all
            // in November and January.
            amounts: changes(&[
                ("2026-10", Some(100)),
                ("2026-12", None),
                ("2027-02", Some(20)),
            ]),
            carry_overs: changes(&[("2026-10", Some(5))]),
            actuals: actuals(&[("2026-10", 30), ("2026-12", 60), ("2027-02", 1)]),
            ..Default::default()
        };
        for (month, expected) in [
            ("2026-09", None),
            ("2026-10", Some(5)),
            ("2026-11", Some(75)),
            ("2026-12", Some(175)),
            ("2027-01", Some(115)),
            ("2027-02", Some(115)),
            ("2027-03", Some(134)),
        ] {
            assert_eq!(history.carried(ym(month)), expected.map(dollars), "{month}");
        }
    }

    #[test]
    fn nothing_before_the_start_counts() {
        let history = History {
            amounts: changes(&[("2027-01", Some(100))]),
            carry_overs: changes(&[("2027-01", Some(240))]),
            actuals: actuals(&[("2026-03", 1_900), ("2027-01", 60)]),
            ..Default::default()
        };
        assert_eq!(history.carried(ym("2026-12")), None);
        assert_eq!(history.carried(ym("2027-01")), Some(dollars(240)));
        assert_eq!(history.carried(ym("2027-02")), Some(dollars(280)));
    }

    #[test]
    fn stopping_and_starting_again_leaves_earlier_months_alone() {
        let history = History {
            amounts: changes(&[("2027-01", Some(60))]),
            carry_overs: changes(&[
                ("2027-01", Some(0)),
                ("2027-04", None),
                ("2027-06", Some(0)),
            ]),
            ..Default::default()
        };
        for (month, expected) in [
            ("2027-03", Some(120)),
            ("2027-04", None),
            ("2027-05", None),
            ("2027-06", Some(0)),
            ("2027-07", Some(60)),
        ] {
            assert_eq!(history.carried(ym(month)), expected.map(dollars), "{month}");
        }
    }

    #[test]
    fn no_budget_is_not_a_budget_of_zero() {
        let figures = |budget: Option<i64>| Figures {
            budget: budget.map(dollars),
            carried: None,
            actual: dollars(20),
        };
        assert_eq!(figures(None).left(), None);
        assert_eq!(figures(Some(0)).left(), Some(dollars(-20)));

        // Spending without a budget still counts in a total.
        let total: Figures = [figures(None), figures(Some(100))].into_iter().sum();
        assert_eq!(total.left(), Some(dollars(60)));
        assert_eq!([figures(None)].into_iter().sum::<Figures>().left(), None);
    }

    #[test]
    fn parses_typed_amounts() {
        for (text, cents) in [
            ("1200", 120_000),
            ("$1,200", 120_000),
            (" 1,200.5 ", 120_050),
            (".50", 50),
            ("0", 0),
            ("1,000,000,000", 100_000_000_000),
        ] {
            let amount = Money::from_cents(cents);
            assert_eq!(parse_budget(text), Ok(Some(amount)), "{text:?}");
            assert_eq!(parse_starting_amount(text), Ok(amount), "{text:?}");
        }
        assert_eq!(parse_budget("  "), Ok(None));
        assert_eq!(parse_starting_amount("  "), Ok(Money::ZERO));
        assert_eq!(parse_starting_amount("-$50"), Ok(dollars(-50)));
    }

    #[test]
    fn refuses_other_amounts() {
        for (text, expected) in [
            ("lots", AmountError::Invalid),
            ("12,00", AmountError::Invalid),
            ("12.345", AmountError::Invalid),
            ("100+50", AmountError::Invalid),
            ("-1", AmountError::Negative),
            ("1000000000.01", AmountError::TooLarge),
        ] {
            assert_eq!(parse_budget(text), Err(expected), "{text:?}");
        }
        assert_eq!(
            parse_starting_amount("-1000000000.01"),
            Err(AmountError::TooLarge)
        );
    }
}
