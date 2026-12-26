//! The groups and categories offered to someone who has none (0018).

use super::model::{GroupKind, NewCategoryGroup};
use crate::kernel::Name;

const GROUPS: &[(&str, GroupKind, &[&str])] = &[
    (
        "Income",
        GroupKind::Income,
        &["Paychecks", "Interest", "Other Income"],
    ),
    (
        "Housing",
        GroupKind::Expense,
        &["Rent & Mortgage", "Home Improvement"],
    ),
    (
        "Bills",
        GroupKind::Expense,
        &[
            "Electric & Gas",
            "Water & Trash",
            "Internet & Phone",
            "Insurance",
            "Subscriptions",
        ],
    ),
    (
        "Food",
        GroupKind::Expense,
        &["Groceries", "Restaurants", "Coffee Shops"],
    ),
    (
        "Transportation",
        GroupKind::Expense,
        &[
            "Fuel",
            "Car Payment",
            "Car Maintenance",
            "Parking & Transit",
        ],
    ),
    (
        "Health",
        GroupKind::Expense,
        &["Medical", "Pharmacy", "Fitness"],
    ),
    (
        "Shopping",
        GroupKind::Expense,
        &["Clothing", "Electronics", "Household Goods"],
    ),
    (
        "Lifestyle",
        GroupKind::Expense,
        &["Entertainment", "Travel", "Personal Care", "Pets"],
    ),
    ("Giving", GroupKind::Expense, &["Gifts", "Charity"]),
    (
        "Other",
        GroupKind::Expense,
        &["Taxes", "Bank Fees", "Cash & Checks", "Miscellaneous"],
    ),
    (
        "Transfers",
        GroupKind::Transfer,
        &["Account Transfer", "Credit Card Payment"],
    ),
];

/// Each group with the names of its categories.
pub fn groups() -> impl Iterator<Item = (NewCategoryGroup, Vec<Name>)> {
    GROUPS.iter().map(|&(group, kind, categories)| {
        let new = NewCategoryGroup {
            name: name(group),
            kind,
        };
        (new, categories.iter().copied().map(name).collect())
    })
}

fn name(text: &str) -> Name {
    Name::new(text).expect("starter names are not blank")
}
