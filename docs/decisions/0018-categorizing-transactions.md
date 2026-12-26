# 0018. Categorizing transactions

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Categories have a model and a repo (0004, 0005, 0009) but no pages, and
every imported transaction is uncategorized (0012). Budgets need both.

A month can have hundreds of transactions, so setting a category must be
quick. Categorization rules come later and will do most of it.

## Options considered

**Where the first categories come from**

- **A migration**: everyone gets them, wanted or not.
- **An empty list**: exact, but slow to set up.
- **A starter set, added by a button**.

**Setting a category**

- **A page per transaction**: too slow for a month.
- **One form for the whole month**: one request, but easy to leave
  without saving.
- **A picker on each row that saves at once**.

**After a category is saved**

- **Swap the row for the saved one**: shows what was stored, but can
  overwrite a choice made while the response was on its way.
- **Swap nothing**: the picker already shows the choice.

**Archived categories in a picker**

- **Leave them out**: a transaction that has one looks uncategorized.
- **Offer one only where it is already used**: the rule from 0011.

**Editing categories and groups**

- **In the list**: compact, but every row needs a form and its errors.
- **A page for each**.

**Splitting a transaction**

- **Now**: needs its own form and rules.
- **Later**.

## Decision

### Categories

- `/categories` lists the active groups with their categories, and has
  forms to add one of each. It is in the menu.
- While there are no groups, it offers a starter set. The set is a Rust
  constant in `categories/starter.rs`, saved through the repo. Once added,
  its categories are like any others.
- `/categories/{id}` renames, moves or archives a category. It offers only
  groups of the same kind (0009). `/category-groups/{id}` renames or
  archives a group.
- Archived ones are in a separate section of the list. Clearing the
  checkbox on their page brings them back.

### Transactions

- Each row of `/transactions` has a picker with the active categories, by
  group. An archived category is offered only where it is already used.
- htmx posts to `/transactions/{id}/category` on every change. A row sends
  one request at a time, and then its latest choice.
- Nothing is swapped after a save. An error replaces the page.
- Without JavaScript, each row has a Save button, and saving redirects back
  to that row.
- A split transaction shows "Split" and has no picker. The handler refuses
  to replace its lines.

### Changes to earlier ADRs

- **0009:** `list_active` and `list_active_groups` are replaced by
  `list_all`, which returns every group with its categories. The pages need
  the archived ones too. `GroupWithCategories::choices` picks the active
  ones.
- **0014:** a picker that saves on change uses `hx-swap="none"`, because
  swapping it can undo a newer choice.
- **0015:** the transactions page shows categories.

## Consequences

- A month can be categorized with only the keyboard.
- Using the arrow keys on a closed picker saves every category passed on
  the way. The last one is what stays.
- Nothing says that a category was saved. If the app isn't running, the
  picker shows a choice that wasn't. Reloading the page shows the truth.
- Every picker repeats the whole list. A month with 200 transactions is
  about 650 KB, which is fine on one PC.
- Transactions can't be split in the app yet.
- Nothing lists the uncategorized transactions of all months together.
- Changing the starter set later doesn't affect categories already added.
- The database needs no migration.
