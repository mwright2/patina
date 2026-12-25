# 0008. Repository conventions

- **Status:** Accepted
- **Date:** 2026-10-17

## Context

Accounts, categories and transactions need repos. 0006 decided the
tooling (`query!` macros, offline data, `#[sqlx::test]`) and 0007 the
schema. This ADR decides how repo code is shaped, what it runs
against, how a unit of work spans several repos, how errors are
reported, and how repos are tested. Like 0005 for models, it sets
patterns every feature follows.

## Options considered

**What repos run against**

- **`impl Executor`**: accepts a pool, connection or transaction, but
  is consumed by its first query, so it can't run several statements.
- **`&mut SqliteConnection`**: one shape for every function; it can
  be reborrowed for each statement, and callers can pass a
  `Transaction` or `PoolConnection` through deref coercion.
- **`impl Acquire`**: most flexible; heavy generic signatures and hard
  lifetime errors.

**Repo shape**

- **A struct holding the pool**: familiar from .NET DI, but its
  methods can't join a caller's transaction.
- **A struct borrowing a connection**: lifetimes on structs for no
  gain.
- **Free functions per feature**.

**Write transactions**

- **Deferred `BEGIN`** (sqlx's default): a transaction that reads and
  then writes can fail with `SQLITE_BUSY` immediately under WAL; the
  busy timeout does not apply.
- **`BEGIN IMMEDIATE`** for every write unit of work: takes the write
  lock up front, so a competing writer waits for the busy timeout.
- **`BEGIN IMMEDIATE`, with multi-statement writes taking
  `&mut Transaction`**: callers can't forget to open one.

**Row mapping**

- **Primitive row fields everywhere**: more conversion code, no
  extra safety.
- **Overrides for types without rules** (IDs, `Money`, `bool`,
  `NaiveDate`); **primitive fields for types with rules** (`Name`,
  enums, `Allocation`), converted through their constructors.

**Errors**

- **`sqlx::Error` directly**: callers can't tell a name conflict from
  a bug.
- **One error enum per feature**: mostly the same variants repeated.
- **One shared `db::Error`**, with domain rules as pure functions in
  models and small feature errors only where a rule applies.

**Tests**

- **Unit tests inside `repo.rs`**: can reach private row structs.
- **Integration tests in `tests/`**: exercise only the public API,
  as callers will.

## Decision

### Shape

- Each feature has `src/<feature>/repo.rs` with `pub async fn`s,
  called as `accounts::repo::insert(...)`. Repo functions are not
  re-exported from the feature module.
- Repo functions take `conn: &mut SqliteConnection` and use
  `&mut *conn` for every query.
- A function that runs several statements which must be atomic takes
  `tx: &mut Transaction<'_, Sqlite>` instead, and uses `&mut **tx`.
- Repos never begin or commit transactions. The caller owns the unit
  of work.

### Units of work

- `db::begin_write(&pool)` opens a transaction with `BEGIN IMMEDIATE`.
  Every unit of work that writes uses it; `pool.begin()` is not used.
- Reads use `pool.acquire()`. A read that needs a consistent view
  across several queries may use `pool.begin()`.
- Dropping a transaction without `commit()` rolls it back, so early
  returns with `?` are safe.

### Rows

- Rows are read with `query_as!` into private `XRow` structs. An
  `into_x(self) -> Result<X, db::Error>` method builds the domain
  type.
- Types without rules are decoded with column overrides
  (`id AS "id: AccountId"`, `archived AS "archived: bool"`,
  `posted_on AS "posted_on: NaiveDate"`). Types with rules are read
  as primitives and built through their constructors.
- `!` and `?` suffixes correct SQLite's nullability inference where
  it is wrong.
- Inserts use `RETURNING id` and return the typed ID.
- `update` takes the full record (`&X`) and writes every mutable
  column. Archiving is `x.archived = true` followed by `update`.

### Errors

- `db::Error` has four variants: `NotFound`, `Conflict` (any
  `UniqueViolation`; in this schema only active names can trigger
  one), `Corrupt(String)` (stored data a constructor rejects) and
  `Database(sqlx::Error)`.
- `From<sqlx::Error>` maps `UniqueViolation` to `Conflict`, so `?`
  converts automatically.
- Domain rules that need stored data, such as the category move rule
  (0005), are pure functions in `model.rs`. The repo loads the data,
  calls the rule, and returns a small feature error wrapping
  `db::Error`.
- New error types derive `thiserror::Error`. Existing hand-written
  kernel errors stay as they are.

### Tests

- Repo tests are integration tests in `tests/<feature>_repo.rs`, using
  `#[sqlx::test]`.
- Round-trip tests set up data through repo functions. List and query
  tests may load SQL fixtures from `tests/fixtures/`.
- Corruption tests insert bad rows with `raw_sql` and assert
  `Corrupt` on load.

### Changes to earlier ADRs

- **0003:** shared test helpers may live in `tests/common/mod.rs`, the
  standard Cargo layout. A `tests/common.rs` would compile as its own
  empty test crate. The `name.rs` rule still applies under `src/`.
- **0006:** `rust-toolchain.toml` pins the exact version in
  `rust-version`. Both are bumped together.

## Consequences

- Every repo function has the same signature shape, and any of them
  can join a caller's transaction.
- Forgetting a transaction for a multi-statement write is a compile
  error.
- Write units of work are serialized by SQLite's write lock and wait
  up to the busy timeout instead of failing immediately.
- `Conflict` doesn't say which constraint failed. If a second unique
  constraint a user can trigger is added, `Conflict` must carry the
  constraint name (parsed from SQLite's message).
- A crate is added: `thiserror`.
- `#[sqlx::test]` reads `DATABASE_URL`, so tests need `.env`.
