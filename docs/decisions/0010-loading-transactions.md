# 0010. Loading transactions

- **Status:** Accepted
- **Date:** 2026-12-25

## Context

A transaction is rebuilt from two tables: its row and its lines
(0004, 0007). Lists load many transactions at once, and each must
pass through `Allocation::split`, so unbalanced or missing lines are
an error on load.

## Options considered

- **One query per transaction for its lines**: N+1 queries.
- **Two queries** (transactions, then their lines) joined in Rust:
  every filter is written twice, and without a read transaction a
  save committed between the two can pair a transaction with lines of
  a different amount, reported as corrupt.
- **One `LEFT JOIN` query**, one row per line, grouped in Rust.
- **`json_group_array`** to return lines as JSON: needs serde, and
  the lines lose compile-time checking.

An inner join would drop a transaction that has no lines instead of
reporting it.

## Decision

- Every load is one `LEFT JOIN` of `transactions` to
  `transaction_lines`, read into one `LineRow` per line.
- `ORDER BY` keeps a transaction's rows together and ends with
  `l.position`. Lists order by `t.posted_on, t.id, l.position`.
- `assemble` groups adjacent rows by ID and rebuilds each transaction
  with `Allocation::split`. No lines or unbalanced lines become
  `db::Error::Corrupt`.
- `insert` and `update` take `&mut sqlx::Transaction`. `update`
  writes the row, deletes the lines and inserts the new ones.
- `delete` takes a connection; lines cascade.
- Query parameters are bound as typed values (`id`, `Money`,
  `NaiveDate`), not with `.get()`.

## Consequences

- Each load is one statement, so it sees a consistent snapshot
  without a read transaction.
- The transaction's columns repeat on every line row.
- `query!` needs literal SQL, so each list function repeats the
  `SELECT`. Changing the columns means editing every copy.
- A missing account or category on insert comes back as
  `db::Error::Database`, from the foreign key.
- Nothing stops a new transaction from using an archived account or
  category. That rule belongs with the import and UI work.
