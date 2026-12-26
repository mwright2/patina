# 0015. Import and transaction pages

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Importing works (0012) but can only be called from code, and nothing
shows the transactions. This ADR adds a page that uploads a bank file
and a page that lists transactions, on the foundation from 0014.

0012 rejects a file with any bad row and skips rows imported before.
The user needs to see both. There is no way to undo an import.

## Options considered

**Choosing the account**

- **One import page with a list of accounts**: easy to leave on the
  wrong one.
- **An import page per account**: the account is chosen first and named
  in the title.

**Before saving**

- **Preview, then confirm**: catches mistakes, but the file must be kept
  between two requests.
- **Save at once**.

**After saving**

- **Redirect, with counts in the address**: follows 0014, but can't list
  the skipped rows.
- **Store a record of each import**: gives a history, but adds a table
  nothing else needs yet.
- **Answer the POST with the result**: reloading sends the file again,
  which is harmless because its rows are then skipped.

**Viewing transactions**

- **One account, all dates**: grows without limit.
- **One month, all accounts**: matches budgets (0004).

**Which month to open on**

- **The current month**: often empty, and needs the local time zone.
- **The newest month that has transactions**.

**Account names in the list**

- **Join in SQL**: more columns in a `SELECT` that 0010 already repeats.
- **Load the accounts separately**.

## Decision

### Importing

- `/accounts/{id}/import` shows the form and receives the file. The
  accounts page links to it.
- The file is read with Axum's `Multipart`, parsed as `BANK_NAME` and
  saved in one `begin_write`. There is no preview.
- The form has no format choice until there is a second format.
- Anything that stops an import is a `Rejection`, shown on the form with
  status 422: no file, too large, interrupted, archived account or a
  `ParseError`. At most 20 bad rows are listed.
- The size limit is Axum's default of 2 MB.
- Success answers with a result page: how many were added, and every
  skipped row.

### Viewing

- `/transactions?month=YYYY-MM` lists that month for every account,
  newest first. Without `month` it opens on the newest month that has
  transactions. An invalid month is 404.
- Names come from a new `accounts::repo::list_all`, which includes
  archived accounts. It is read after the transactions, so no account
  can be missing.
- Categories are not shown until they can be assigned.

### Changes to earlier ADRs

- **0012:** the message for `BadRows` no longer has a count, because the
  page lists the rows.
- **0014:** a successful POST may answer with a page instead of a
  redirect if sending it again is harmless.

## Consequences

- Importing into the wrong account can't be undone in the app. Undoing
  an import should come before that matters often.
- Reloading a result page after an upload without JavaScript asks to
  send the form again. Doing so changes nothing.
- An import holds the write lock until it finishes. Another write waits
  at most 5 seconds (0006), which only a very large file would exceed.
- Every import reads the whole file into memory, up to 2 MB.
- A month is one page, however many transactions it has.
- An address with an ID that isn't a number gets Axum's plain message,
  not an error page.
- Axum's `multipart` and `query` features are turned on.
