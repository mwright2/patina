# 0019. Categorization rules

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Every imported transaction is uncategorized and gets its category by hand
(0018). The same payees come back every month, often with a store number
that varies. A year of history will be imported at some point, which is
too much to do by hand.

## Options considered

**How a rule matches a payee**

- **The exact payee**: needs a rule for every store number.
- **A regular expression**: powerful, but easy to get wrong.
- **Contains a text, ignoring case**.

**When several rules fit**

- **An order set by the user**: full control, and something to maintain.
- **The longest text**: usually the most specific, with nothing to set.

**When rules run**

- **On import only**: doesn't help with what is already there.
- **On import, and on existing transactions when a rule is saved**.

**Transactions that already have a category**

- **Never change them**: a wrong rule has to be fixed by hand.
- **Always change them**: loses choices made by hand.
- **Only when asked**.

**Avoiding a rule that matches too much**

- **Save at once**: one short word can change hundreds of transactions.
- **A preview of what would change**.

**Knowing which rule set a category**

- **Store the rule on each line**: a rule could be undone, but every edit
  has to keep it right.
- **Don't**.

## Decision

### Rules

- A new feature module, `rules`. A rule is a `Pattern` and a category. A
  pattern is plain text with single spaces, and is never blank.
- A rule fits a payee that contains its pattern, ignoring case.
- If several fit, the longest pattern wins, and then the older rule.
- A rule whose category is archived is ignored until the category is
  active again. The list says so. A rule can't be saved with one.
- Patterns are unique, ignoring case.

### Applying them

- `import::repo::save` gives each new transaction the category of its
  rule. The result page says how many got one.
- Saving a rule applies it once, to transactions without a category. With
  "Also change transactions that already have a category", it also changes
  those with a different one.
- It never changes split transactions, or ones that another rule fits
  better.
- Matching is done in Rust for both, so that a preview, a save and an
  import can't disagree. Changes go through the transactions repo (0017).

### Pages

- `/rules` lists the rules and is in the menu. `/rules/new` and
  `/rules/{id}` share a form.
- The form has two buttons. Preview lists what would change and saves
  nothing. It comes first, so Enter previews.
- Each transaction links to `/rules/new?transaction=ID`, which fills in its
  payee and category. Saving goes back to that transaction. The address
  has the ID, not the payee, because addresses are logged (0014).
- Deleting a rule leaves the categories it has set.

### Schema

- `category_rules` holds the pattern and the category. Its ID is
  `AUTOINCREMENT`, because rules are deleted (0017).

### Changes to earlier ADRs

- **0012:** imported transactions can have a category.
- **0017:** the undo page no longer says "since" about categorized
  transactions, because the import may have set the category itself.

## Consequences

- One rule can categorize a year of a payee's transactions.
- A short pattern can match by accident: "ace" is in "PALACE". The preview
  shows it.
- A wrong rule is fixed by editing it and changing transactions that
  already have a category. That also replaces choices made by hand for the
  same payee.
- Clearing a transaction's category doesn't protect it from the next rule
  that is saved.
- Deleting or shortening a rule doesn't run the others again.
- Rules can't look at the amount or the account, so one payee can't get
  different categories.
- Every preview reads every transaction it could change.
- Categories set by a rule count as changes on the undo page. Importing
  the file again sets them again.
