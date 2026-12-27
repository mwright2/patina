# 0022. Account balances

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Accounts have transactions but no balance (0004, 0012, 0016). About a year
of older transactions will be imported later, and must not change what an
account holds today.

The bank's QFX has a ledger balance (LEDGERBAL), which leaves out pending
transactions, and an available one. Its date is the moment of the download,
in local time. That is so even in a file for older months, whose balance is
then today's.

The first import was made before balances were saved. Importing its file
again adds nothing, so nothing is recorded (0017).

## Options considered

**What a balance starts from**

- **A typed opening balance**: older transactions imported later make
  today's balance wrong.
- **The balance in the bank's file**: needs no typing, but a CSV has none.
- **A typed balance for a date**: works for every account.

**What is stored**

- **Today's balance**: every import, undo and edit must update it.
- **What the bank said, and when**: the rest is calculated.

**Several balances for one account**

- **Keep the newest**: nothing to compare it with.
- **Keep all**: each one checks the transactions since the one before.

**When the bank and Patina disagree**

- **Add an adjusting transaction**: hides a missing or doubled one.
- **Show the difference**.

**Transactions on the day of a balance** (they have no time)

- **All after it**: counts most of them twice.
- **All in it**: misses what posts later that day.
- **All in it, but remember what Patina had then**.

**A file that adds only a balance**

- **Don't record an import** (0017): the balance can't be undone.
- **Record one**.

**A balance that can't be read**

- **Reject the file**: blocks its transactions for something secondary.
- **Import the rest, and say so**.

## Decision

### Schema

- `account_balances` holds a moment in local time, the amount, and the
  import it came from, or NULL if it was typed. An account has at most one
  for each moment.
- `day_total` is the total of the transactions of that day that Patina had
  when the balance was saved.
- Its ID is `AUTOINCREMENT` (0017).

### Calculating

- A new feature module, `balances`. `Ledger` does the calculation, without a
  database. Nothing calculated is stored.
- An account's balance is its newest saved one plus every transaction dated
  after that day. Transactions of the day itself count as included.
- An account without a saved balance has none. It isn't zero.
- Every balance is compared with the one before it plus the transactions
  between them. What arrived later on either balance's own day may or may
  not be in it, so there is a difference only if it remains either way.
- The newest balance is used even if it differs.

### Importing

- LEDGERBAL is read with its date and time, as written (0016). AVAILBAL is
  ignored. A balance is saved with its sign, so a card's must be negative
  (0004).
- An import is recorded if it adds a transaction or a balance. A file with a
  moment that is already saved adds no balance.
- Undoing an import deletes its balance. The one before it then counts.
- A balance that a second import of the same file added belongs to that
  second import.

### Typing a balance

- One typed for today is for that moment. One for an earlier day is for the
  end of it, as on a statement. Typing an earlier day again replaces it.
- A typed balance can be removed. One from a file goes with its import.
- Amounts are limited as in 0020.

### Pages

- `/accounts` shows each active account's balance, what it is from and how
  old that is. Under them is the total, which names accounts without a
  balance as left out.
- It shows the newest difference until something explains it, in words:
  "$50.00 less than expected between Nov 30, 2026 and Dec 26, 2026".
- `/accounts/{id}/balances` lists the saved balances, each compared with the
  one before, and has the form.
- An import's result page shows the file's balance and the account's.
- An archived account isn't on the list or in the total. Its own page still
  works, but has no form (0011).
- There is no htmx on the balances page.

### Tests

- `Ledger` is tested without a database, including transactions that arrive
  later on the day of a balance.
- The route tests import files, among them older transactions after a
  balance, and undo them.
- A migration test imports a file again that was imported before 0006.

### Changes to earlier ADRs

- **0004, 0012, 0016:** balances are no longer deferred.
- **0017:** an import that adds only a balance is recorded.
- **0020:** the parser and limit for typed amounts move to
  `kernel::amount`.

## Consequences

- Importing older files never changes today's balance.
- Every QFX import refreshes the balance, so it is rarely calculated far.
- A purchase that posts later on the day of a download is missing from the
  balance until the next import.
- A difference that can't be explained stays on the accounts page. It goes
  away if one of its two balances is removed or undone.
- Two mistakes that cancel out aren't noticed.
- Undoing an import can show a difference until its file is imported again.
- Some banks write what is owed on a card as a positive number. Check this
  with the first card file, because it would be added to the total.
- Pending transactions aren't included, and the pages say so.
- Balances over time are left for reports.
