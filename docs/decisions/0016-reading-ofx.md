# 0016. Reading OFX files

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

0012 decided to parse OFX by hand once there was a real file. The bank
offers QFX and QBO, which are OFX with extra tags, as well as CSV. Its
QFX is version 1.02 (SGML), and has an ID (FITID) for every transaction
and a ledger balance, but no memos.

With two formats, one account could be filled from both. Their keys
never match (0012), so every transaction would be added twice.

## Options considered

**Choosing the format**

- **The user picks it**: one more thing to get wrong.
- **The file extension**: can be renamed, and several mean OFX.
- **The content**: `<OFX>` is in every OFX file.

**An account filled from two formats**

- **Allow it**: silently doubles the account.
- **Warn**: the choice to continue is never right.
- **Refuse it**.
- **Match rows across formats by date and amount**: guesses wrong when
  two purchases are equal.

**Dates with a time and zone**

- **Convert to local time**: can move a transaction to another day.
- **Use the date as written**: the day the bank posted it.

## Decision

### Shape

- `import::file` has what the formats share: `ParseError`, `RowError`,
  text decoding and date parsing. `file::parse` picks `ofx::parse` if
  the file contains `<OFX>`, and `csv::parse` otherwise.
- `Statement` records its `Format`, and adds the format's prefix to
  every key.

### Parsing

- The text is split at each `<` into a tag, its value and a line number.
  This reads SGML, where values have no end tag, and XML.
- A transaction is what lies between `<STMTTRN>` and `</STMTTRN>`. Its
  date, amount, FITID, NAME and MEMO are read; other tags are ignored.
- The payee is NAME, or MEMO if there is no NAME. The description kept
  with the import record is both.
- The first eight digits of the date are used. Time and zone are
  ignored.
- The key is `ofx|FITID|date|cents|n`, as 0012 decided.
- The file is rejected if it has several accounts, a currency other than
  USD, or no `</OFX>` at the end. A transaction without a FITID or in
  another currency is a bad row.
- An account number inside a transaction belongs to a transfer's other
  side and is ignored.

### One format per account

- `import::repo::save` returns `ImportError::OtherFormat` if the account
  has keys from another format. The import page explains it.

### Changes to earlier ADRs

- **0012:** `ParseError` moved from `import::csv` to `import::file`, and
  `save` returns `ImportError` instead of `SaveError`.
- **0015:** `BANK_NAME` is used only for files that aren't OFX.

## Consequences

- A transaction whose payee the bank revises is still recognized. One
  whose date or amount changes is imported twice.
- If a bank changes FITIDs on every download, its OFX files import
  everything again each time. Check this before using them.
- An account can't change format, even if all its transactions are
  deleted, because their keys are kept. It needs a new account.
- Payees from OFX can be shorter than from CSV, because NAME is limited
  to 32 characters.
- The ledger balance is not saved yet. It is left for the balances ADR.
- Investment accounts are not supported.
