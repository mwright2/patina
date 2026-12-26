# 0011. Archived accounts and categories on transactions

- **Status:** Accepted
- **Date:** 2026-12-25

## Context

0010 left open whether a new or edited transaction may use an archived
account or category. Import is about to create transactions in bulk, so
the rule is needed first. Transactions that already use something now
archived must stay loadable and editable.

## Options considered

**Where the rule is enforced**

- **A layer above the repos**: repos stay simple, but every caller has
  to remember the check.
- **A SQLite trigger**: can't be bypassed, but gives poor errors and
  hides a domain rule in SQL.
- **The repo, calling a pure rule in `model.rs`**: the pattern 0008
  and 0009 already use, at the cost of extra reads on each save.

**Editing a transaction that uses something archived**

- **Reject the save**: old transactions become read-only until the
  account or category is unarchived.
- **Allow any archived reference on update**: an edit could newly pick
  something archived.
- **Allow only what the stored transaction already uses**.

## Decision

- **Insert:** the account and every category must be active.
- **Update:** an archived account or category is allowed only if the
  stored transaction already uses it. Categories are compared across
  the whole transaction, not line by line, because lines have no
  identity (0004).
- **Load and delete** don't check.
- A category counts as archived if it or its group is archived,
  matching `list_active` (0009).
- The rule is `transactions::model::check_account` and
  `check_category`, returning `ArchivedError`. `repo::insert` and
  `repo::update` load the data inside the caller's transaction, call
  the rule, and return `repo::SaveError`.
- Import follows the same rule, with no exception. To import history
  into an archived account, unarchive it first.

## Consequences

- No caller can create a transaction that newly uses something
  archived.
- Old transactions can still be edited, split and recategorized.
- Once an archived category is removed from a transaction and saved,
  it can't be put back without unarchiving it.
- Each save reads the account and each line's category. `update` also
  loads the stored transaction, so it returns `Corrupt` if that is
  corrupt.
- A missing account or category is now `NotFound`, not a foreign key
  error in `Database` (changes 0010). `NotFound` doesn't say which
  record was missing.
