use std::{cmp::Reverse, collections::HashMap, fmt};

use chrono::NaiveDate;

use crate::kernel::{AccountId, CategoryId, Money, TransactionId, YearMonth};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub amount: Money,
    pub category_id: Option<CategoryId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allocation {
    amount: Money,
    lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocationError {
    NoLines,
    Unbalanced { amount: Money, allocated: Money },
}

impl fmt::Display for AllocationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AllocationError::NoLines => f.write_str("a transaction needs at least one line"),
            AllocationError::Unbalanced { amount, allocated } => {
                write!(f, "lines total {allocated}, but the amount is {amount}")
            }
        }
    }
}

impl std::error::Error for AllocationError {}

impl Allocation {
    pub fn single(amount: Money, category_id: Option<CategoryId>) -> Self {
        Allocation {
            amount,
            lines: vec![Line {
                amount,
                category_id,
            }],
        }
    }

    pub fn split(amount: Money, lines: Vec<Line>) -> Result<Self, AllocationError> {
        if lines.is_empty() {
            return Err(AllocationError::NoLines);
        }

        let allocated: Money = lines.iter().map(|line| line.amount).sum();
        if allocated != amount {
            return Err(AllocationError::Unbalanced { amount, allocated });
        }

        Ok(Allocation { amount, lines })
    }

    pub fn amount(&self) -> Money {
        self.amount
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn is_split(&self) -> bool {
        self.lines.len() > 1
    }

    /// The part of the amount with this category, or without one for `None`.
    /// `None` if there is no such part.
    pub fn amount_in(&self, category_id: Option<CategoryId>) -> Option<Money> {
        self.lines
            .iter()
            .filter(|line| line.category_id == category_id)
            .map(|line| line.amount)
            .reduce(|a, b| a + b)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTransaction {
    pub account_id: AccountId,
    pub date: NaiveDate,
    pub payee: String,
    pub allocation: Allocation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    pub id: TransactionId,
    pub account_id: AccountId,
    pub date: NaiveDate,
    pub payee: String,
    pub allocation: Allocation,
}

impl Transaction {
    pub fn month(&self) -> YearMonth {
        YearMonth::of(self.date)
    }

    /// What a page showed of this transaction, sent back with its ID. The ID
    /// alone isn't enough, because SQLite can give a deleted transaction's ID to
    /// a new one.
    pub fn seen(&self) -> String {
        let cents = self.allocation.amount().cents();
        format!("{} {cents} {}", self.date, self.payee)
    }

    fn uses_category(&self, id: CategoryId) -> bool {
        self.allocation
            .lines()
            .iter()
            .any(|line| line.category_id == Some(id))
    }
}

/// Transactions without a category that have the same payee (0021).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayeeGroup {
    /// The newest one stands for the group, and its payee is the one shown.
    pub newest: TransactionId,
    pub date: NaiveDate,
    pub payee: String,
    pub count: usize,
    pub total: Money,
}

/// Payees are compared as rules compare them, ignoring case (0019).
pub fn is_same_payee(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Groups transactions by payee, the largest group first and then by name.
/// They must be sorted oldest first.
pub fn group_by_payee(transactions: &[Transaction]) -> Vec<PayeeGroup> {
    let mut groups: HashMap<String, PayeeGroup> = HashMap::new();
    for txn in transactions {
        let (count, total) = groups
            .get(&txn.payee.to_lowercase())
            .map_or((0, Money::ZERO), |group| (group.count, group.total));
        groups.insert(
            txn.payee.to_lowercase(),
            PayeeGroup {
                newest: txn.id,
                date: txn.date,
                payee: txn.payee.clone(),
                count: count + 1,
                total: total + txn.allocation.amount(),
            },
        );
    }

    let mut groups: Vec<PayeeGroup> = groups.into_values().collect();
    groups.sort_by_cached_key(|group| (Reverse(group.count), group.payee.to_lowercase()));
    groups
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArchivedError {
    #[error("account {0} is archived")]
    Account(AccountId),
    #[error("category {0} is archived")]
    Category(CategoryId),
}

/// An archived account can stay on a transaction that already uses it, but
/// can't be newly picked (0011). `stored` is `None` for a new transaction.
pub fn check_account(
    id: AccountId,
    archived: bool,
    stored: Option<&Transaction>,
) -> Result<(), ArchivedError> {
    let already_used = stored.is_some_and(|txn| txn.account_id == id);
    if archived && !already_used {
        return Err(ArchivedError::Account(id));
    }
    Ok(())
}

/// The same rule for a line's category. Which line used it doesn't matter.
pub fn check_category(
    id: CategoryId,
    archived: bool,
    stored: Option<&Transaction>,
) -> Result<(), ArchivedError> {
    let already_used = stored.is_some_and(|txn| txn.uses_category(id));
    if archived && !already_used {
        return Err(ArchivedError::Category(id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dollars(cents: i64) -> Money {
        Money::from_cents(cents)
    }

    fn line(cents: i64, category: Option<i64>) -> Line {
        Line {
            amount: dollars(cents),
            category_id: category.map(CategoryId::new),
        }
    }

    fn transaction(allocation: Allocation) -> Transaction {
        Transaction {
            id: TransactionId::new(1),
            account_id: AccountId::new(1),
            date: NaiveDate::from_ymd_opt(2026, 10, 31).unwrap(),
            payee: "Grocer".to_owned(),
            allocation,
        }
    }

    #[test]
    fn single_is_one_balanced_line() {
        let allocation = Allocation::single(dollars(-4_250), None);
        assert_eq!(allocation.amount(), dollars(-4_250));
        assert_eq!(allocation.lines(), [line(-4_250, None)]);
        assert!(!allocation.is_split());
    }

    #[test]
    fn accepts_balanced_split() {
        let lines = vec![line(-6_000, Some(1)), line(-4_000, Some(2))];
        let allocation = Allocation::split(dollars(-10_000), lines).unwrap();
        assert_eq!(allocation.lines().len(), 2);
        assert!(allocation.is_split());
    }

    #[test]
    fn finds_the_part_with_a_category() {
        let lines = vec![line(-60, Some(1)), line(-30, None), line(-10, Some(1))];
        let allocation = Allocation::split(dollars(-100), lines).unwrap();
        let part = |id: Option<i64>| allocation.amount_in(id.map(CategoryId::new));
        assert_eq!(part(Some(1)), Some(dollars(-70)));
        assert_eq!(part(None), Some(dollars(-30)));
        assert_eq!(part(Some(2)), None);
    }

    #[test]
    fn accepts_mixed_signs() {
        let lines = vec![line(-12_000, Some(1)), line(2_000, Some(2))];
        assert!(Allocation::split(dollars(-10_000), lines).is_ok());
    }

    #[test]
    fn rejects_no_lines() {
        assert_eq!(
            Allocation::split(dollars(-100), vec![]),
            Err(AllocationError::NoLines)
        );
    }

    #[test]
    fn rejects_unbalanced_split() {
        let lines = vec![line(-6_000, Some(1)), line(-3_000, Some(2))];
        assert_eq!(
            Allocation::split(dollars(-10_000), lines),
            Err(AllocationError::Unbalanced {
                amount: dollars(-10_000),
                allocated: dollars(-9_000),
            })
        );
    }

    #[test]
    fn belongs_to_month_of_its_date() {
        let txn = transaction(Allocation::single(dollars(-500), None));
        assert_eq!(txn.month(), YearMonth::new(2026, 10).unwrap());
    }

    #[test]
    fn groups_by_payee_with_the_largest_first() {
        let on_day = |id: i64, payee: &str, cents: i64| Transaction {
            id: TransactionId::new(id),
            date: NaiveDate::from_ymd_opt(2026, 10, id as u32).unwrap(),
            payee: payee.to_owned(),
            ..transaction(Allocation::single(dollars(cents), None))
        };
        let groups = group_by_payee(&[
            on_day(1, "Grocer", -300),
            on_day(2, "CAFE #7", -450),
            on_day(3, "Cafe #12", -500),
            on_day(4, "GROCER", 100),
        ]);

        let shown: Vec<_> = groups
            .iter()
            .map(|g| (g.newest.get(), g.payee.as_str(), g.count, g.total.cents()))
            .collect();
        assert_eq!(
            shown,
            [
                (4, "GROCER", 2, -200),
                (3, "Cafe #12", 1, -500),
                (2, "CAFE #7", 1, -450),
            ]
        );
    }

    #[test]
    fn archived_account_is_allowed_only_if_already_used() {
        let stored = transaction(Allocation::single(dollars(-500), None));
        let used = AccountId::new(1);
        let other = AccountId::new(2);

        assert_eq!(check_account(other, false, None), Ok(()));
        assert_eq!(check_account(used, true, Some(&stored)), Ok(()));
        assert_eq!(
            check_account(used, true, None),
            Err(ArchivedError::Account(used))
        );
        assert_eq!(
            check_account(other, true, Some(&stored)),
            Err(ArchivedError::Account(other))
        );
    }

    #[test]
    fn archived_category_is_allowed_only_if_already_used() {
        let lines = vec![line(-300, None), line(-200, Some(1))];
        let stored = transaction(Allocation::split(dollars(-500), lines).unwrap());
        let used = CategoryId::new(1);
        let other = CategoryId::new(2);

        assert_eq!(check_category(other, false, None), Ok(()));
        assert_eq!(check_category(used, true, Some(&stored)), Ok(()));
        assert_eq!(
            check_category(used, true, None),
            Err(ArchivedError::Category(used))
        );
        assert_eq!(
            check_category(other, true, Some(&stored)),
            Err(ArchivedError::Category(other))
        );
    }
}
