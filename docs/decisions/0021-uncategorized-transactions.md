# 0021. Uncategorized transactions across months

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Rules (0019) categorize most of what is imported. The rest can only be
found one month at a time (0018, 0020). About a year of older transactions
will be imported at some point, which leaves hundreds without a category.

Many of them share a payee. Others share one but need different
categories, such as checks or a large online store.

## Options considered

**Where it lives**

- **`/transactions` without a month**: no new page, but it needs other rows
  and another form.
- **A new page**.

**What a row is**

- **A transaction**: simple, but the same choice is made many times.
- **A payee**: far fewer choices, but wrong for payees such as checks.
- **A payee, with a page for its transactions one by one**.

**Saving**

- **On every change** (0018): nothing to forget, but the arrow keys would
  change a whole group at every step. A second change must also know which
  transactions the first one changed.
- **A button for each row**: loses what was chosen in other rows.
- **One form with every choice on the page**: can be left without saving.

**What a choice changes**

- **Every transaction the row stood for**: an old page can undo choices made
  since.
- **Only those that still have no category**.

**Size** (a picker is about 3 KB)

- **Everything on one page**: about 750 KB for 250 payees.
- **One shared `<datalist>`**: small, but accepts any text and works
  differently from the other pickers.
- **Pages**.

**Order**

- **Newest first**.
- **By name**: similar payees are together.
- **Most transactions first, then by name**.

## Decision

### Pages

- `/uncategorized` has one row per payee, from every month: how many
  transactions, the newest date, the total and a picker. Payees are
  compared ignoring case, as rules do.
- `/uncategorized/{id}` has one row for each uncategorized transaction with
  the same payee as that one. The address has an ID, not the payee, because
  addresses are logged (0014).
- It is in the menu. The budget page links to it beside the link for one
  month. An import's result page says how many transactions have no category
  and links to it.
- It says how many transactions are left.
- The payee with the most transactions is first, and then by name. One
  payee's transactions are newest first.
- A page has 50 rows. `skip` in the address is how many rows to pass over.

### Saving

- A page is one form. Save stores every choice on it, or none if one of the
  categories has been archived. It then shows the same place again, where
  saved rows are gone and later ones have moved up.
- "Next page" passes over only the rows that were left, so none is missed.
- What leads away from a row, such as Rule, is a button that saves first.
  Only the menu and other plain links lose choices.
- A choice changes only transactions that still have no category.
- Each row is sent with its payee. An ID alone isn't enough, because SQLite
  can give a deleted transaction's ID to a new one.
- There is no htmx on these pages, so they work the same without
  JavaScript, and nothing is swapped (0018).

### Rules

- A category chosen here is for what exists now, from exactly this payee.
  A rule is also for similar payees and later imports.
- Each payee has a Rule button. The rule form starts with the category just
  chosen, and leads back to this page, also when canceled.

### Split transactions

- One with a part that has no category is listed below, with that part and
  a link to its month. It isn't counted as left, because it can't be
  changed in the app yet.

### Database

- No migration. The index on `transaction_lines.category_id` finds the rows.
- Grouping is done in Rust, as rules are matched in Rust (0019).

### Changes to earlier ADRs

- **0018:** a picker on these pages is saved with a button.
- **0020:** without JavaScript, setting a category on a filtered
  transactions page leads back to that page.

## Consequences

- A year of transactions takes a few pages of choices, and fewer with rules.
- Choices are lost if the page is left through the menu without saving.
- A saved row is gone. To correct it, use its month or a rule.
- A choice also covers transactions of that payee that were imported after
  the page was opened.
- Every view reads all uncategorized transactions.
- "Show every payee" leads to the first page, not to the one it was opened
  from.
- In a filtered month without JavaScript, a row that no longer fits is gone,
  so the page opens at the top.
- When splits can be edited, their list here should link to that.
