use std::{
    fs,
    path::{Path, PathBuf},
};

use patina::db::{self, ConnectError};
use sqlx::SqlitePool;

/// Creates a database as the first version of the app left it, with one account.
async fn create_version_1(path: &Path) {
    let pool = SqlitePool::connect_with(db::connect_options(path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(1, &pool).await.unwrap();
    sqlx::raw_sql("INSERT INTO accounts (id, name, kind) VALUES (7, 'Checking', 'checking')")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

async fn version(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await
        .unwrap()
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

#[tokio::test]
async fn connect_creates_migrates_and_configures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("patina.db");

    let pool = db::connect(&path).await.unwrap();

    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&pool)
        .await
        .unwrap();
    let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
        .fetch_one(&pool)
        .await
        .unwrap();
    let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    let account_kinds: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM account_kinds")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(journal_mode, "wal");
    assert_eq!(synchronous, 1); // NORMAL
    assert_eq!(foreign_keys, 1);
    assert_eq!(account_kinds, 4);
    pool.close().await;

    // Connecting again finds nothing to migrate.
    let pool = db::connect(&path).await.unwrap();
    pool.close().await;

    // Neither a new nor an up-to-date database is backed up.
    assert!(!dir.path().join("backups").exists());
}

#[tokio::test]
async fn connect_backs_up_before_migrating() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("patina.db");
    create_version_1(&path).await;

    let pool = db::connect(&path).await.unwrap();
    assert!(version(&pool).await > 1);
    pool.close().await;

    let backups = files_in(&dir.path().join("backups"));
    assert_eq!(backups.len(), 1, "{backups:?}");
    let name = backups[0].file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("patina-v1-") && name.ends_with("Z.db"),
        "{name}"
    );

    // The backup holds the old schema and the data.
    let backup = SqlitePool::connect_with(db::connect_options(&backups[0]))
        .await
        .unwrap();
    assert_eq!(version(&backup).await, 1);
    let account: i64 = sqlx::query_scalar("SELECT id FROM accounts")
        .fetch_one(&backup)
        .await
        .unwrap();
    assert_eq!(account, 7);
    backup.close().await;
}

#[tokio::test]
async fn failed_backup_stops_the_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("patina.db");
    create_version_1(&path).await;
    // A file where the folder should be makes the backup fail.
    fs::write(dir.path().join("backups"), "").unwrap();

    let err = db::connect(&path).await.unwrap_err();
    assert!(matches!(err, ConnectError::Backup(_)), "{err:?}");

    let pool = SqlitePool::connect_with(db::connect_options(&path))
        .await
        .unwrap();
    assert_eq!(version(&pool).await, 1);
    pool.close().await;
}
