# 0009. Category kind is fixed

- **Status:** Accepted
- **Date:** 2026-12-25

## Context

0005 allows a category to move only between groups of the same kind.
Building the categories repo raised two cases it didn't cover:
changing a group's kind, which changes the kind of every category in
it, and what archiving a group means for its categories.

## Options considered

**Changing a group's kind**

- **Allow it**: bypasses 0005's move rule for whole groups.
- **Allow it only while the group is empty**: one more rule that reads
  stored data.
- **Never**: a wrong kind is fixed by creating a new group, moving the
  categories, and archiving the old group.

**Categories of an archived group**

- **Untouched**: they stay in pickers under a hidden group.
- **Archive them too**: changes rows the user didn't touch, and
  unarchiving the group can't tell which to restore.
- **Hidden**: active lists skip categories whose group is archived.

## Decision

- A category's kind is its group's kind, and it never changes. This
  covers both moving a category (0005) and changing a group's kind.
- The rule is `categories::model::check_kind_unchanged`, returning
  `KindChangeError`. `repo::update` and `repo::update_group` load the
  stored kinds inside the caller's transaction and call it; both
  return `repo::UpdateError`.
- Archiving a group doesn't change its categories. `list_active`
  returns active categories in active groups.

## Consequences

- One rule, one error type and one test pair cover both cases.
- Categories in an archived group keep their names reserved, because
  0007's unique index only looks at the category's own `archived`.
- Moving a category into an archived group isn't prevented.
- A missing target group on a move is reported as `NotFound`, the
  same as a missing category.
