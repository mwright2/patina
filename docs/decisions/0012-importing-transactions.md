# 0012. Importing transactions

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Transactions come from bank exports (0001). The first source is a CSV 
from one bank. Files overlap, because each export covers a date
range, so importing must recognize rows it has seen. CSV rows have no
ID. OFX has one (FITID), but some banks reuse it or change it on every
download. There is no web layer yet.

## Options considered

**Input**

- **A path**: puts file I/O in the parser; uploads have no path.
- **`impl Read`**: generics for files of a few KB.
- **`&[u8]`**: works for uploads and tests, and allows the encoding to
  be detected.

**OFX/QFX**

- **A crate**: `ofx-kit` is the best available, but is new, and one bad
  field rejects the file with only the first error.
- **By hand**: few fields are needed, and one scanner can read both
  SGML and XML.

**CSV mappings**

- **Rust constants**: compile-checked; a new bank needs a rebuild.
- **A TOML file**: no rebuild; adds serde and a file to deploy.
- **A table**: best once a UI can edit it.

**Remembering what was imported**

- **A column on `transactions`** (0007): forgets a deleted transaction,
  so importing again brings it back. Moving a transaction to another
  account also loses it.
- **A separate table**: survives both and leaves `transactions` alone.

**Bad rows**

- **Skip and report**: a partial import is easy to miss without a UI.
- **Reject the file, reporting every bad row**.

## Decision

### Shape

- A new feature module, `import`. Parsing is pure:
  `csv::parse(&[u8], &CsvFormat)` returns a `Statement` or a
  `ParseError`. `repo::save` writes a `Statement` to one account.
- The caller parses first, then opens one `begin_write` per file.
- `Statement` doesn't depend on the file format. OFX, and SimpleFIN if
  added, will produce the same type.

### CSV

- The `csv` crate reads the file. Text is UTF-8, or Windows-1252 if it
  isn't valid UTF-8 (`encoding_rs`).
- A `CsvFormat` names a bank's columns. Formats are constants, starting
  with `BANK_NAME`. Columns are found by header name, not position.
- The date is the posted date (0004). Years before 1900 are rejected,
  because `%Y` reads `26` as the year 26.
- Debits must not be positive and credits must not be negative. Exactly
  one of them must be filled in.
- Amounts may have a sign, a `$` and correctly placed thousands commas.
  Four decimal places are accepted if the last two are zeros. Anything
  else is an error until a bank needs it.
- The payee is the short description with whitespace collapsed. The
  long description is stored unchanged with the import record.
- A file with more than one account is rejected.
- One bad row rejects the file. Every bad row is reported with its line
  number.

### OFX/QFX

Parsed by hand, when there is a real file to support. It will also
reject files with several accounts or a currency other than USD.

### De-duplication

- `transaction_imports` holds one row per imported transaction, with
  primary key `(account_id, import_key)`.
- A CSV key is `csv|date|cents|payee column|n`. `n` counts rows in the
  file that are otherwise identical, so two equal purchases on one day
  are `1` and `2`. OFX keys will use FITID, date, amount and `n`.
- Keys are readable text, not hashes.
- Deleting a transaction sets `transaction_id` to NULL and keeps the
  key, so it is not imported again.

### Result

`save` returns the new transaction IDs and the rows it skipped as
duplicates. Imported transactions are uncategorized.

### Changes to earlier ADRs

- **0004, 0007:** the external ID is a separate table, not a field on
  `Transaction` or a column on `transactions`.
- **0004:** anchoring account balances is deferred to its own ADR.

## Consequences

- Importing overlapping files is safe, and a rejected file can be
  fixed and imported again.
- If one export ends partway through a day and the next holds only a
  second identical purchase, that purchase is skipped. It appears in
  the list of duplicates.
- If the bank revises a date, amount or description, the transaction is
  imported twice. That is visible, unlike a lost one.
- Changing how a key is built makes old rows import again.
- An account should be imported from one file format only, because keys
  from different formats never match.
- A transaction entered by hand is not matched to its imported copy.
- The transaction date and check number are not stored.
- Categorization rules, balances and a way to undo a deletion are left
  for later ADRs.
- Backing up before migrations (0006) must exist before the first
  migration that runs after real data is imported.
- Crates added: `csv` and `encoding_rs`.
- It isn't known whether pending transactions appear with a blank posted
  date. If they do, they reject the file until a rule for skipping them
  is added.
