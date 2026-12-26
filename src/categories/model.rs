use std::{
    fmt::{self, Display},
    str::FromStr,
};

use crate::kernel::{CategoryGroupId, CategoryId, Name};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupKind {
    Income,
    Expense,
    Transfer,
}

impl GroupKind {
    pub const ALL: [GroupKind; 3] = [GroupKind::Income, GroupKind::Expense, GroupKind::Transfer];

    pub const fn as_str(self) -> &'static str {
        match self {
            GroupKind::Income => "income",
            GroupKind::Expense => "expense",
            GroupKind::Transfer => "transfer",
        }
    }

    /// The name shown to the user. Unlike `as_str`, it is free to change.
    pub const fn label(self) -> &'static str {
        match self {
            GroupKind::Income => "Income",
            GroupKind::Expense => "Expense",
            GroupKind::Transfer => "Transfer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseGroupKindError(String);

impl fmt::Display for ParseGroupKindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown group kind: {:?}", self.0)
    }
}

impl std::error::Error for ParseGroupKindError {}

impl Display for GroupKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for GroupKind {
    type Err = ParseGroupKindError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        GroupKind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == s)
            .ok_or_else(|| ParseGroupKindError(s.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCategoryGroup {
    pub name: Name,
    pub kind: GroupKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryGroup {
    pub id: CategoryGroupId,
    pub name: Name,
    pub kind: GroupKind,
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCategory {
    pub group_id: CategoryGroupId,
    pub name: Name,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: CategoryId,
    pub group_id: CategoryGroupId,
    pub name: Name,
    pub archived: bool,
}

/// A group and everything in it, including what is archived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupWithCategories {
    pub group: CategoryGroup,
    pub categories: Vec<Category>,
}

impl GroupWithCategories {
    /// What a picker offers from this group: the active categories, and the
    /// one already chosen even if it is archived (0011).
    pub fn choices(&self, chosen: Option<CategoryId>) -> Vec<&Category> {
        self.categories
            .iter()
            .filter(|category| !self.is_archived(category) || chosen == Some(category.id))
            .collect()
    }

    /// Whether one of this group's categories is archived, itself or through
    /// the group (0009).
    pub fn is_archived(&self, category: &Category) -> bool {
        self.group.archived || category.archived
    }
}

// A category's kind is its group's kind, and it never changes (0005, 0009).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("category kind cannot change from {from} to {to}")]
pub struct KindChangeError {
    pub from: GroupKind,
    pub to: GroupKind,
}

pub fn check_kind_unchanged(from: GroupKind, to: GroupKind) -> Result<(), KindChangeError> {
    if from == to {
        Ok(())
    } else {
        Err(KindChangeError { from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_through_text() {
        for kind in GroupKind::ALL {
            assert_eq!(kind.as_str().parse::<GroupKind>(), Ok(kind));
        }
    }

    #[test]
    fn rejects_unknown_kinds() {
        for input in ["", "Income", "expenses", "savings"] {
            assert_eq!(
                input.parse::<GroupKind>(),
                Err(ParseGroupKindError(input.to_owned())),
                "input: {input:?}"
            );
        }
    }

    #[test]
    fn same_kind_is_allowed() {
        for kind in GroupKind::ALL {
            assert_eq!(check_kind_unchanged(kind, kind), Ok(()));
        }
    }

    #[test]
    fn different_kinds_are_rejected() {
        let err = check_kind_unchanged(GroupKind::Expense, GroupKind::Income).unwrap_err();
        assert_eq!(
            err,
            KindChangeError {
                from: GroupKind::Expense,
                to: GroupKind::Income
            }
        );
        assert_eq!(
            err.to_string(),
            "category kind cannot change from expense to income"
        );
    }

    #[test]
    fn choices_are_active_or_already_chosen() {
        let category = |id, archived| Category {
            id: CategoryId::new(id),
            group_id: CategoryGroupId::new(1),
            name: Name::new("Some category").unwrap(),
            archived,
        };
        let mut food = GroupWithCategories {
            group: CategoryGroup {
                id: CategoryGroupId::new(1),
                name: Name::new("Food").unwrap(),
                kind: GroupKind::Expense,
                archived: false,
            },
            categories: vec![category(1, false), category(2, true), category(3, true)],
        };
        let ids = |group: &GroupWithCategories, chosen: Option<i64>| -> Vec<i64> {
            let choices = group.choices(chosen.map(CategoryId::new));
            choices.iter().map(|category| category.id.get()).collect()
        };

        assert_eq!(ids(&food, None), [1]);
        assert_eq!(ids(&food, Some(2)), [1, 2]);

        food.group.archived = true;
        assert!(ids(&food, None).is_empty());
        assert_eq!(ids(&food, Some(1)), [1]);
    }
}
