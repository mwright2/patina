# Patina

A self-hosted personal budgeting app, inspired by Monarch.

Patina imports transactions from bank exports (CSV/OFX), categorizes them,
and tracks spending against monthly category budgets with rollover.
It's designed to run on a machine you own, with your data stored locally
in SQLite.

**Status:** early development.

## Building

Requires Rust 1.99+ (the toolchain is pinned to 1.99 via `rust-toolchain.toml`).

    cargo build
    cargo run

## Running

`cargo run`, then open <http://127.0.0.1:7284>. Press Ctrl+C to stop.

Patina answers only this PC and has no login, so anyone who can use this
PC can open it.

| Variable          | Default          | Meaning                                        |
| ----------------- | ---------------- | ---------------------------------------------- |
| `PATINA_DATABASE` | `data/patina.db` | Database file                                  |
| `PATINA_PORT`     | `7284`           | Port                                           |
| `PATINA_LOG`      | `info`           | `off`, `error`, `warn`, `info`, `debug`, `trace` |

## Development

Install sqlx-cli, used for migrations and compile-time query data:

      cargo install sqlx-cli --version ~0.9 --no-default-features --features sqlite

Tests that use `#[sqlx::test]` read `DATABASE_URL` from `.env`, so create
it before running `cargo test`.
      
Create a `.env` file pointing at a throwaway development database
(never at `data/`):

    DATABASE_URL=sqlite:dev.db

Then create and migrate it:

    sqlx database setup

After changing any `query!` or `query_as!` call, refresh the offline
query data and commit `.sqlx/`:

    cargo sqlx prepare -- --all-targets

## Your data

All real financial data — the SQLite database and any bank export files —
lives in `data/`, which is git-ignored. Never commit real data.
Test fixtures use fake data and live under `tests/fixtures/`.

### Restoring a backup

Before upgrading the database, Patina saves a copy in `data/backups/`.
The `v` number in the name is the database version it holds. These
copies are on the same disk, so keep your own backups elsewhere too.

To go back to one:

1. Stop Patina.
2. Move `patina.db`, `patina.db-wal` and `patina.db-shm` (the last two
   may not exist) out of `data/` and into a folder together. A leftover
   `-wal` file can corrupt the restored database.
3. Copy the backup to `data/patina.db`.
4. Start the version of Patina you used before the upgrade. The newer
   version would upgrade the database again.

Anything entered after the backup was made is not in it.

## Design

Architecture decisions are recorded in [`docs/decisions/`](docs/decisions/).

## License

Apache-2.0. See [LICENSE](LICENSE).
