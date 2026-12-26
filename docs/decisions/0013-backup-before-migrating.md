# 0013. Backup before migrating

- **Status:** Accepted
- **Date:** 2026-12-26

## Context

Migrations run on real data as soon as the app starts, and they only go
forward (0006). If one of several pending migrations fails, the earlier
ones stay applied, and the previous version of the app refuses to open
the database. A backup is then the only way back. 0006 and 0012 both
call for one before migrations run on real data.

## Options considered

**When**

- **Only when migrations are pending**: rare, and covers this risk.
- **Every start**: also helps undo mistakes, but needs cleanup rules.
- **On a schedule**: the best general protection, but needs a
  scheduler.

**Detecting pending migrations**

- **sqlx's `Migrate` trait**: no SQL against a table we don't own.
- **Querying `_sqlx_migrations`**: simple, but fails on a new database.

**Copying**

- **A file copy**: misses anything still in the WAL.
- **`VACUUM INTO`**: a complete, consistent copy in one file.

**Retention**

- **Keep all**: no code that deletes financial data.
- **Keep the last few**: repeated failed starts could push out older
  backups.

**If the backup fails**

- **Warn and continue**: no protection when it is needed.
- **Refuse to start**.

**Restoring**

- **Steps in the README**.
- **A `restore` command**: more code for something this rare.

## Decision

- `db::connect` backs up the database when it has applied migrations
  and others are pending. A new or up-to-date database is not backed
  up.
- Backups are made with `VACUUM INTO` and go in `backups/` beside the
  database file, named `<name>-v<version>-<UTC time>.db`. The version
  is the last migration applied before the upgrade.
- The copy is written as `.partial` and renamed when complete, so a
  `.db` file there is always finished.
- If the backup fails, `connect` returns `ConnectError::Backup` and
  migrates nothing.
- Backups are never deleted by the app.
- Restoring is manual, with steps in the README.

### Changes to earlier ADRs

- **0006:** `db::connect` returns `ConnectError` instead of
  `sqlx::Error`. The backup code is in `src/db/backup.rs`.

## Consequences

- An upgrade can be undone by restoring the backup and running the
  previous version of the app. Anything entered since is lost.
- This is a safety net for migrations only. Backups are on the same
  disk as the database, so they don't protect against losing it.
  Regular backups are a separate decision.
- An upgrade needs free disk space for a second copy.
- If a migration keeps failing, each start adds another backup, to be
  deleted by hand.
- An interrupted backup leaves a `.partial` file that can be deleted.
- Names are precise to the second. Two backups in the same second
  leave only the later one.
