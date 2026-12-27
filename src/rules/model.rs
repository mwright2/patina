use std::{cmp::Reverse, fmt};

use chrono::NaiveDate;

use crate::kernel::{CategoryId, Money, RuleId, TransactionId};

/// Text to look for in a payee. Never blank, with single spaces, as payees are
/// imported (0012).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern(String);

impl Pattern {
    pub fn new(text: &str) -> Option<Self> {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then_some(Pattern(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the payee contains the pattern, ignoring case.
    pub fn matches(&self, payee: &str) -> bool {
        payee.to_lowercase().contains(&self.0.to_lowercase())
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRule {
    pub pattern: Pattern,
    pub category_id: CategoryId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: RuleId,
    pub pattern: Pattern,
    pub category_id: CategoryId,
}

impl NewRule {
    pub fn into_rule(self, id: RuleId) -> Rule {
        Rule {
            id,
            pattern: self.pattern,
            category_id: self.category_id,
        }
    }
}

/// Orders rules that fit the same payee: the greatest wins. That is the longest
/// pattern, because it says the most, and then the older rule.
pub fn rank(pattern: &Pattern, id: RuleId) -> (usize, Reverse<RuleId>) {
    (pattern.as_str().chars().count(), Reverse(id))
}

/// The rule for a payee, if any fits.
pub fn find<'a>(rules: &'a [Rule], payee: &str) -> Option<&'a Rule> {
    rules
        .iter()
        .filter(|rule| rule.pattern.matches(payee))
        .max_by_key(|rule| rank(&rule.pattern, rule.id))
}

/// A transaction that saving a rule would categorize.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub id: TransactionId,
    pub date: NaiveDate,
    pub payee: String,
    pub amount: Money,
    /// What it has now.
    pub category_id: Option<CategoryId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: i64, pattern: &str) -> Rule {
        Rule {
            id: RuleId::new(id),
            pattern: Pattern::new(pattern).unwrap(),
            category_id: CategoryId::new(1),
        }
    }

    #[test]
    fn patterns_are_trimmed_and_never_blank() {
        let pattern = Pattern::new("  CORNER   CAFE ").unwrap();
        assert_eq!(pattern.as_str(), "CORNER CAFE");
        assert_eq!(Pattern::new(" \t "), None);
    }

    #[test]
    fn matches_anywhere_ignoring_case() {
        let pattern = Pattern::new("corner cafe").unwrap();
        assert!(pattern.matches("CORNER CAFE"));
        assert!(pattern.matches("SQ *Corner Cafe #12"));
        assert!(!pattern.matches("CORNER GROCER"));
        // It is plain text, not a wildcard or a regular expression.
        assert!(!Pattern::new("C.*E").unwrap().matches("CAFE"));
    }

    #[test]
    fn the_longest_pattern_wins_and_then_the_older_rule() {
        let rules = [rule(1, "acme"), rule(2, "acme fuel"), rule(3, "fuel stop")];
        let found = |payee| find(&rules, payee).map(|rule| rule.id.get());

        assert_eq!(found("ACME #4"), Some(1));
        assert_eq!(found("ACME FUEL #4"), Some(2));
        assert_eq!(found("ACME FUEL STOP"), Some(2));
        assert_eq!(found("GROCER"), None);
    }
}
