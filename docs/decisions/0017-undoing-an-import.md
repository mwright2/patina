# 0017. Undoing an import

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

A file imported into the wrong account can only be fixed by restoring a
copy of the database (0015). Deleting its transactions isn't enough,
because their keys are kept on purpose (0012), and the account stays
tied to that file format (0016).

`transaction_imports` doesn't say which rows came from the same file.
Real data has already been imported that way and must be kept.

## Options considered

**What to store about an import**

- **Account, time and file name**: the format is in the keys, and counts
  can be queried.
- **Also the format and counts**: saves a query, but they can drift from
  the rows.

**Linking `transaction_imports` to it**

- **A nullable column**: one `ALTER TABLE`, but every query must handle
  rows without an import.
- **A `NOT NULL` column**: needs the table rebuilt.

**Rows imported before this**

- **No import**: they can't be undone.
- **One import per account**: they can be undone, but only together.

**Transactions changed since the import**

- **Refuse to undo**: one category would block the fix.
- **Keep the changed ones**: they stay in the wrong account, and importing
  the file again duplicates them.
- **Delete them, after saying how many there are**.

**Rows that a later file skipped as duplicates**

- **Record every skipped row, and hand it to the later import**: more data
  and code for a rare case.
- **Only undo the newest import**: an old mistake costs every import since.
- **Delete them**: importing the later file again brings them back.

**An import that added nothing**

- **Record it**: a fuller history, with nothing to undo.
- **Don't**.

**The record of an undone import**

- **Keep it, marked as undone**: a history, but every query must skip it.
- **Delete it**.

**Where the list lives**

- **On each account**: hard to find after picking the wrong account.
- **One page for all accounts**.

**Confirming**

- **`hx-confirm`**: needs JavaScript.
- **A page with a form**: works without it, and has room to say what will
  be lost.

## Decision

### Schema

- `imports` has one row per import that added transactions: account, UTC
  time and file name.
- `transaction_imports.import_id` is `NOT NULL` and refers to it. The
  migration rebuilds the table.
- Each account with older rows gets one import that holds them all. Its
  time and file name are NULL.
- `imports.id` is `AUTOINCREMENT`. SQLite otherwise reuses a deleted
  row's ID, so an undo page left open could undo a different import.

### Undoing

- `import::repo::undo` deletes the import's transactions, their keys and
  the import, in the caller's transaction.
- Every transaction the import created is deleted, even if it was edited,
  categorized, split or moved to another account.
- Transactions deleted earlier are forgotten too, so importing the file
  again brings them back. Deleting a single transaction is still
  remembered (0012).
- An import into an archived account can be undone, because 0011 doesn't
  check deletes.
- An account with no keys left accepts any file format.

### Pages

- `/imports` lists every import, newest first, and is in the menu.
- `/imports/{id}/undo` shows what will be deleted and how many of those
  transactions were categorized, split or moved. Its form does the undo
  and redirects to the list.
- That form has no `hx-post`. htmx would keep the undo page's address,
  which no longer exists.
- The result page links to undoing that import, if it added anything.
- Times are shown in the PC's time zone.

### Queries across features

- A repo may join another feature's tables to read. It changes them only
  through that feature's repo.

### Tests

- `tests/migrations.rs` migrates to the version before, adds rows as the
  old app did, then finishes migrating and compares them.

### Changes to earlier ADRs

- **0007:** `imports` uses `AUTOINCREMENT`.
- **0012:** `save` also takes the file name, and `ImportSummary` has the
  import's ID.
- **0015:** imports are recorded. Reloading a result page is harmless only
  until that import is undone.
- **0016:** an account can change format once all its imports are undone.

## Consequences

- A file in the wrong account is fixed by undoing it and importing it
  again. Work done on its transactions is lost.
- Undoing can't be reversed, and leaves no trace in the app.
- Imports made before this can't be undone one by one.
- After undoing an import whose rows were also in a later file, that file
  must be imported again. The undo page says so.
- Without JavaScript, reloading a result page after an undo imports the
  file again, once the browser has asked. That import can be undone.
- Edits to a date, amount or payee are deleted but not counted, because
  the original isn't kept. Nothing can edit them yet.
- File names are stored as the bank wrote them.
- chrono's `clock` feature replaces `now`. No crates are added.
