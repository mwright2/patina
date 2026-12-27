use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use crate::kernel::{AccountId, BalanceId, ImportId, Money};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBalance {
    pub account_id: AccountId,
    pub as_of: NaiveDateTime,
    pub amount: Money,
}

/// What an account held at some moment, according to the bank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Balance {
    pub id: BalanceId,
    pub as_of: NaiveDateTime,
    pub amount: Money,
    /// The total of the transactions of that day that Patina had when this was
    /// saved.
    pub day_total: Money,
    /// The import it came from. `None` if it was typed.
    pub import_id: Option<ImportId>,
}

/// An account's transactions of one day.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Day {
    pub total: Money,
    pub count: i64,
}

/// Everything needed to work out an account's balance. Nothing worked out from
/// it is stored, so importing or undoing something can't leave it wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ledger {
    /// Oldest first.
    pub balances: Vec<Balance>,
    /// From the day of the oldest balance on.
    pub days: BTreeMap<NaiveDate, Day>,
}

/// An account's balance now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub amount: Money,
    /// The balance it is worked out from.
    pub from: Balance,
    /// How many transactions have been added to that.
    pub later: i64,
    /// The newest difference that nothing has explained yet, even if the
    /// balances after it are as expected.
    pub unexplained: Option<Check>,
}

/// How much more a balance is than Patina expected from an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    pub since: NaiveDate,
    pub until: NaiveDate,
    /// Zero if it is as expected, and negative if it is less.
    pub difference: Money,
}

impl Check {
    pub fn is_ok(&self) -> bool {
        self.difference == Money::ZERO
    }

    /// In words, so that it doesn't depend on color.
    pub fn describe(&self) -> String {
        let difference = self.difference;
        if self.is_ok() {
            "As expected".to_owned()
        } else if difference < Money::ZERO {
            format!("{} less than expected", -difference)
        } else {
            format!("{difference} more than expected")
        }
    }
}

impl Ledger {
    /// The newest balance and every transaction after its day. `None` if there
    /// is no balance to start from.
    pub fn current(&self) -> Option<Current> {
        let from = self.balances.last()?;
        let day = from.as_of.date();
        let later = self.days.range(day..).filter(|(date, _)| **date > day);
        let (total, count) = later.fold((Money::ZERO, 0), |(total, count), (_, day)| {
            (total + day.total, count + day.count)
        });
        Some(Current {
            amount: from.amount + total,
            from: from.clone(),
            later: count,
            unexplained: (0..self.balances.len())
                .rev()
                .filter_map(|index| self.check(index))
                .find(|check| !check.is_ok()),
        })
    }

    /// Compares a balance with the one before it and the transactions between
    /// them. `None` for the oldest.
    pub fn check(&self, index: usize) -> Option<Check> {
        let next = &self.balances[index];
        let previous = &self.balances[index.checked_sub(1)?];
        let (first, last) = (previous.as_of.date(), next.as_of.date());
        let between: Money = self
            .days
            .range(first..=last)
            .filter(|(date, _)| **date > first)
            .map(|(_, day)| day.total)
            .sum();
        let difference = |after_previous: Money, after_next: Money| {
            next.amount - (previous.amount + between + after_previous - after_next)
        };

        // A transaction only has a date, so one that arrived after a balance of
        // the same day may or may not be in it. There is a difference only if
        // it remains either way.
        let after_previous = self.arrived_after(previous);
        let after_next = self.arrived_after(next);
        let is_explained = [after_previous, Money::ZERO].iter().any(|&a| {
            [after_next, Money::ZERO]
                .iter()
                .any(|&b| difference(a, b) == Money::ZERO)
        });
        Some(Check {
            since: first,
            until: last,
            difference: if is_explained {
                Money::ZERO
            } else {
                difference(after_previous, after_next)
            },
        })
    }

    /// The transactions of a balance's day that Patina got after saving it.
    fn arrived_after(&self, balance: &Balance) -> Money {
        let day = self.days.get(&balance.as_of.date());
        day.copied().unwrap_or_default().total - balance.day_total
    }
}

/// The moment a typed balance is for: now, or the end of an earlier day. `None`
/// for a day that hasn't come yet.
pub fn moment(date: NaiveDate, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let end = NaiveTime::from_hms_opt(23, 59, 59).expect("a valid time");
    if date > now.date() {
        None
    } else if date == now.date() {
        now.with_nanosecond(0)
    } else {
        Some(date.and_time(end))
    }
}

/// How long ago a day was, in words.
pub fn age(date: NaiveDate, today: NaiveDate) -> String {
    match (today - date).num_days() {
        ..=0 => "today".to_owned(),
        1 => "1 day ago".to_owned(),
        days => format!("{days} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dollars(amount: i64) -> Money {
        Money::from_cents(amount * 100)
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    /// Balances as (day, hour, amount, total of that day at the time), and
    /// transactions as (day, amount).
    fn ledger(balances: &[(u32, u32, i64, i64)], transactions: &[(u32, i64)]) -> Ledger {
        let mut days: BTreeMap<NaiveDate, Day> = BTreeMap::new();
        for &(day, amount) in transactions {
            let day = days.entry(date(day)).or_default();
            day.total += dollars(amount);
            day.count += 1;
        }
        let balances = balances
            .iter()
            .map(|&(day, hour, amount, day_total)| Balance {
                id: BalanceId::new(1),
                as_of: date(day).and_hms_opt(hour, 0, 0).unwrap(),
                amount: dollars(amount),
                day_total: dollars(day_total),
                import_id: None,
            })
            .collect();
        Ledger { balances, days }
    }

    /// Between the newest balance and the one before it.
    fn difference(ledger: &Ledger) -> Money {
        ledger.check(ledger.balances.len() - 1).unwrap().difference
    }

    #[test]
    fn without_a_balance_there_is_nothing_to_show() {
        assert_eq!(ledger(&[], &[(1, -50)]).current(), None);
    }

    #[test]
    fn adds_what_came_after_the_day_of_the_newest_balance() {
        let ledger = ledger(
            &[(1, 9, 500, 0), (20, 9, 2_000, -30)],
            &[(10, 1_530), (20, -30), (21, -100), (21, -50), (24, 25)],
        );
        let current = ledger.current().unwrap();
        assert_eq!(current.amount, dollars(1_875));
        assert_eq!(current.later, 3);
        assert_eq!(current.from.amount, dollars(2_000));
        assert_eq!(current.unexplained, None);
        assert_eq!(ledger.check(1).unwrap().describe(), "As expected");
    }

    #[test]
    fn shows_how_far_a_balance_is_from_what_was_expected() {
        let short = ledger(&[(1, 9, 2_000, 0), (20, 9, 1_450, 0)], &[(10, -500)]);
        let check = short.check(1).unwrap();
        assert_eq!(check.difference, dollars(-50));
        assert_eq!(check.describe(), "$50.00 less than expected");
        // The bank's newest balance still counts.
        assert_eq!(short.current().unwrap().amount, dollars(1_450));

        let over = ledger(&[(1, 9, 2_000, 0), (20, 9, 1_575, 0)], &[(10, -500)]);
        let check = over.check(1).unwrap();
        assert_eq!(check.describe(), "$75.00 more than expected");
        assert_eq!(over.check(0), None);
    }

    #[test]
    fn a_difference_stays_until_it_is_explained() {
        let balances = [(1, 9, 2_000, 0), (10, 9, 1_950, 0), (20, 9, 1_950, 0)];
        let found = ledger(&balances, &[]).current().unwrap();
        assert_eq!(found.amount, dollars(1_950));
        let check = found.unexplained.unwrap();
        assert_eq!((check.since, check.until), (date(1), date(10)));
        assert_eq!(check.difference, dollars(-50));

        let explained = ledger(&balances, &[(5, -50)]).current().unwrap();
        assert_eq!(explained.unexplained, None);
    }

    #[test]
    fn what_posts_later_on_the_same_day_is_not_a_difference() {
        // -40 posted after the first file was downloaded, on the same day.
        let next_week = ledger(
            &[(20, 9, 2_000, -25), (27, 9, 1_960, 0)],
            &[(20, -25), (20, -40)],
        );
        assert_eq!(difference(&next_week), Money::ZERO);

        let same_day = ledger(
            &[(20, 9, 2_000, -25), (20, 21, 1_960, -65)],
            &[(20, -25), (20, -40)],
        );
        assert_eq!(difference(&same_day), Money::ZERO);
        assert_eq!(same_day.current().unwrap().amount, dollars(1_960));
    }

    #[test]
    fn a_file_for_older_months_can_know_less_of_its_day_than_the_bank() {
        // The first file was for older months, so it had no transactions of the
        // 20th, but its balance did.
        let older_first = ledger(
            &[(20, 9, 1_975, 0), (20, 10, 1_975, -25)],
            &[(3, -10), (20, -25)],
        );
        assert_eq!(difference(&older_first), Money::ZERO);

        let next_is_older = ledger(&[(10, 9, 2_000, 0), (20, 9, 1_975, 0)], &[(20, -25)]);
        assert_eq!(difference(&next_is_older), Money::ZERO);
    }

    #[test]
    fn a_typed_balance_is_for_now_or_the_end_of_an_earlier_day() {
        let now = date(20).and_hms_milli_opt(9, 30, 15, 250).unwrap();
        let at = |day| moment(date(day), now).map(|moment| moment.to_string());
        assert_eq!(at(20).as_deref(), Some("2026-12-20 09:30:15"));
        assert_eq!(at(19).as_deref(), Some("2026-12-19 23:59:59"));
        assert_eq!(at(21), None);
    }

    #[test]
    fn says_how_old_it_is() {
        for (day, expected) in [
            (21, "today"),
            (20, "today"),
            (19, "1 day ago"),
            (1, "19 days ago"),
        ] {
            assert_eq!(age(date(day), date(20)), expected);
        }
    }
}
