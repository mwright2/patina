# 0023. Splitting transactions

- **Status:** Accepted
- **Date:** 2026-12-27

## Context

One purchase can belong to several categories, such as groceries and a
gift from the same store. The model and the budget already support this
(0004, 0020), but a transaction can't be split in the app. The
uncategorized page lists split transactions that it can't change (0021).

## Options considered

**Where**

- **In the row on the transactions page**: close to the transaction, but
  needs JavaScript to add parts, and every part repeats the picker (0018).
- **A page for one transaction**.

**Amounts**

- **With the sign that is stored**: every part of a purchase needs a minus.
- **Relative to the transaction**: 40 is a part of what was spent, or of
  what was received.

**The last part**

- **Type every amount**: needs a calculator.
- **One blank amount gets what is left**.
- **JavaScript that shows what is left**: helps while typing, but the server
  must check it anyway.

**Amounts that don't add up**

- **Put the rest in an uncategorized part**: hides a typing mistake.
- **Refuse, and say how much is missing**.

**Number of parts**

- **Fixed**.
- **A few, and a button for more**.

**Undoing a split**

- **A separate button**: has to guess which category to keep.
- **Saving only one part**.

## Decision

### Page

- `/transactions/{id}/split` has a category and an amount for each part. It
  starts with room for four parts, and always for one more than there are.
  "Add more parts" shows the page again with what was typed.
- A transaction that isn't split starts with its category and a blank
  amount. Adding a part is then enough, and the first one gets the rest.
- It works without JavaScript. The form has no htmx, because it leads to
  another page (0017).

### Amounts

- An amount is positive if it goes the same way as the transaction. A
  discount within a purchase is negative.
- At most one amount can be blank, and something must be left for it.
- A part can't be zero. Two parts can have the same category.
- If the amounts don't add up, nothing is saved, and the page says how much
  they are short or over.
- A row without a category or an amount is ignored. One with only an amount
  is a part without a category.
- One part takes the whole amount, and the transaction isn't split any more.
- The rules are in `divide`, which needs no database.

### Saving

- The form sends back what the page showed: the date, amount and payee, and
  the parts. If any of them has changed since, nothing is saved.
- An archived category can stay on a transaction that uses it (0011).

### Links

- The transactions page has a Split link beside Rule. A split transaction
  shows its parts and an Edit link.
- The uncategorized pages have a Split button for each single transaction,
  which saves the choices on the page first (0021). Their list of split
  transactions links to editing.
- Saving and Cancel lead back to the page it was opened from. The address
  says which one that is.

### Database

- No migration.

### Changes to earlier ADRs

- **0018, 0021:** transactions can be split in the app, and split ones
  changed.
- **0018, 0021:** pages that set the category of one transaction also send
  back its date, amount and payee. SQLite can give a deleted transaction's
  ID to a new one, and an old page would then change the wrong one. This was
  fixed before this ADR.

## Consequences

- Budgets, rules and undoing an import need no changes. A rule still never
  changes a split transaction (0019).
- What is left isn't shown while typing. Leaving an amount blank avoids
  needing it.
- Undoing an import and importing the file again loses its splits, as it
  does categories (0017).
- Parts have no description, so a gift and a toy in one category look the
  same.
- Two transactions with the same date, amount and payee still can't be told
  apart by an old page.
