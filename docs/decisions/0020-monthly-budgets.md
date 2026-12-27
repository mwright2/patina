# 0020. Monthly budgets

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Transactions have categories (0018, 0019), so spending can be compared
with a plan: an amount per category per month, in the style of Monarch
(0004). Some categories, such as car maintenance, should build up over
months. Others, such as groceries, should start fresh.

Past months keep changing. Files are imported late, transactions are
recategorized and imports are undone (0017). About a year of older
transactions will be imported at some point, and must not create a large
carry-over.

## Options considered

**Storing an amount**

- **One row per category and month**: simple to read, but every new month
  has to be filled, and a GET can't do that (0014).
- **An amount that holds until the next one**: new months need nothing. A
  one-off has to be followed by a row that restores the old amount, and
  that row then hides later changes.
- **The same, plus separate amounts for one month only**.

**Carry-over**

- **Stored for each month**: quick to read, but every change to an old
  transaction must update all later months.
- **Calculated from a start month**: always right, and reads more rows.

**Which categories carry over**

- **All**, **none**, or **a choice for each, off by default**.

**What is carried**

- **Only what is left**: overspending is forgotten.
- **What is left and what is overspent**.

**Where carrying over starts**

- **The first budget or transaction**: importing older data changes it.
- **A chosen month, with a starting amount**.

**Turning it on or off later**

- **One switch for all months**: also changes what past months show.
- **From a chosen month on**.

**No budget**

- **The same as zero**: every unplanned category looks overspent.
- **Different from zero**.

**Income**

- **Leave it out**.
- **An expected amount**: shows whether the budgets fit the income.

**Uncategorized transactions**

- **Ignore them**: the totals look complete when they aren't.
- **A row in the table**: looks like a category (0004).
- **A notice with a link**.

**Archived categories with a budget**

- **Hide them**: past months lose amounts, or totals don't add up.
- **End the budget when archiving**: a change nobody asked for, which
  unarchiving can't reverse.
- **Keep the budget until it is cleared**.

**Editing**

- **Save each field on change** (0018): the totals need swapping while the
  next amount is typed.
- **Inputs on the budget page**: links between them slow down the Tab key.
- **A separate page with one form**.

**Typed amounts**

- **Only what `Money` parses** (0002): refuses `$1,200`.
- **The parser that import has**.

## Decision

### Schema

- `budget_amounts` holds an amount for a category and month. With
  `one_month` 0 it holds until the next such row. With 1 it is for that
  month only, and wins. A NULL amount is no budget.
- `budget_carry_overs` holds when carrying over starts, with the starting
  amount, and when it stops, with NULL.
- Months are `TEXT` in `YYYY-MM` form, with a CHECK.

### Calculating

- `budgets::repo::load` reads what a month needs into one `History` per
  category. `History` does the calculation, without a database.
- Left is budget plus carried over minus spent. Nothing calculated is
  stored.
- Carried over is the starting amount, plus the budget minus the spending
  of every month since the start. It continues across years. A month
  without a budget counts as zero there.
- Only expense categories carry over. Nothing before the start month
  counts.
- Starting or stopping replaces every later start and stop.

### What counts

- Spent is the negated sum of the category's lines, so a refund lowers it
  and each part of a split counts in its own category (0004). Money in on
  an expense category is treated as a refund.
- Income categories can have an expected amount, compared with what was
  received. The page shows how much of it isn't budgeted.
- Transfer categories are on neither page and in no total.
- A category without a budget or carry-over has nothing in Left and is
  never over. Its spending is in the totals, and the page says how much.
- The page says how many transactions have no category, and links to them.
- An archived category is shown in months where it has a budget, spending
  or something carried over. Its budget goes on until it is cleared.
- Every month shows a category in the group it is in now. Its kind can't
  change (0009), so only group totals differ.

### Pages

- `/budget?month=YYYY-MM` shows a month, and opens on the current one. It
  is in the menu.
- Overspending is shown as "$50.00 over", in words as well as color.
- `/budget/edit?month=` has every amount in one form, with last month's
  spending beside it. The changes apply from that month on, or to that
  month only. One wrong amount saves nothing.
- Each field is sent with the value the page first showed. Only fields that
  differ from it are saved, so an old page can't undo other changes.
- `/budget/carry-over/{id}` starts, moves and stops carrying over.
- `/transactions` takes `category=ID` or `category=none`. For a split
  transaction it then shows only the part that fits.
- These pages have no htmx. Both forms lead to another page (0017).

### Typed amounts

- `import::amount` moves to `kernel::amount`, so `$1,200`, `1200` and
  `.50` can be typed. Sums such as `100+50` can't.
- A budget can't be negative. A starting amount can.
- Amounts are limited to one billion dollars. Otherwise a typing mistake
  could overflow a total, and the page to correct it would fail too.

### Tests

- `History` is tested without a database: carrying over a year boundary,
  and months with no budget or no transactions.
- The repo tests cover importing, recategorizing and undoing an import.
- The route tests compare whole table rows, as text.

### Changes to earlier ADRs

- **0002:** a form converts typed amounts with `parse_amount`, as import
  adapters do.
- **0015:** the transactions page can be filtered by category.

## Consequences

- A new month has its budget without anything being written.
- Changing an old transaction or amount changes every later carry-over
  after the start month, without a warning.
- Changing an amount in a past month also changes the months after it, up
  to the next change, unless it is for that month only.
- Saving an amount without changing it does nothing, so a one-month amount
  can't be made permanent by choosing "on" alone.
- Stopping drops what was left. Starting again needs a starting amount to
  bring it back.
- Archiving a category with a budget doesn't remove it from later months.
  The page says how to.
- A month reads every transaction back to the earliest start.
- Without JavaScript, setting a category on a filtered transactions page
  leads back to the unfiltered month.
- Spending in a year or an average per month is left for reports.
