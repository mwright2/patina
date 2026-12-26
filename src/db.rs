mod backup;

use std::{path::Path, time::Duration};

use sqlx::{
    Sqlite, SqliteConnection, Transaction,
    error::ErrorKind,
    migrate::{Migrate, MigrateError, Migrator},
    sqlite::{
        SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
    },
};

const MAX_CONNECTIONS: u32 = 4;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

static MIGRATOR: Migrator = sqlx::migrate!();
/// sqlx's default name for the table that records applied migrations.
const MIGRATIONS_TABLE: &str = "_sqlx_migrations";

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("could not open the database")]
    Open(#[from] sqlx::Error),
    #[error("could not back up the database, so it was not migrated")]
    Backup(#[source] sqlx::Error),
    #[error("could not migrate the database")]
    Migrate(#[from] MigrateError),
}

pub fn connect_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(BUSY_TIMEOUT)
}

/// Opens the database, backing it up first if it is about to be migrated
/// (0013).
pub async fn connect(path: &Path) -> Result<SqlitePool, ConnectError> {
    let pool = SqlitePoolOptions::new()
        .max_connections(MAX_CONNECTIONS)
        .connect_with(connect_options(path))
        .await?;

    let mut conn = pool.acquire().await?;
    if let Some(version) = version_to_back_up(&mut conn).await? {
        backup::create(&mut conn, path, version)
            .await
            .map_err(ConnectError::Backup)?;
    }
    drop(conn);

    MIGRATOR.run(&pool).await?;

    Ok(pool)
}

/// The database's current version if migrations are pending. `None` if it is
/// up to date, or new and so has nothing to back up.
async fn version_to_back_up(conn: &mut SqliteConnection) -> Result<Option<i64>, MigrateError> {
    conn.ensure_migrations_table(MIGRATIONS_TABLE).await?;
    let applied: Vec<i64> = conn
        .list_applied_migrations(MIGRATIONS_TABLE)
        .await?
        .iter()
        .map(|migration| migration.version)
        .collect();

    let pending = MIGRATOR.iter().any(|m| !applied.contains(&m.version));
    if pending {
        Ok(applied.into_iter().max())
    } else {
        Ok(None)
    }
}

pub async fn begin_write(pool: &SqlitePool) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("record not found")]
    NotFound,
    #[error("a record with that name already exists")]
    Conflict(#[source] sqlx::Error),
    #[error("corrupt data: {0}")]
    Corrupt(String),
    #[error(transparent)]
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        let kind = err.as_database_error().map(|e| e.kind());
        match kind {
            Some(ErrorKind::UniqueViolation) => Error::Conflict(err),
            _ => Error::Database(err),
        }
    }
}
