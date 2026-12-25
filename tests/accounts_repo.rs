use patina::{
    accounts::{AccountKind, NewAccount, repo},
    db,
    kernel::{AccountId, Name},
};
use sqlx::SqlitePool;

fn new_account(name: &str, kind: AccountKind) -> NewAccount {
    NewAccount {
        name: Name::new(name).unwrap(),
        kind,
    }
}

#[sqlx::test]
async fn insert_then_get_round_trips(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let new = new_account("Joint Checking", AccountKind::Checking);

    let id = repo::insert(&mut conn, &new).await.unwrap();
    let account = repo::get(&mut conn, id).await.unwrap();

    assert_eq!(account.id, id);
    assert_eq!(account.name, new.name);
    assert_eq!(account.kind, AccountKind::Checking);
    assert!(!account.archived);
}

#[sqlx::test]
async fn get_missing_is_not_found(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let err = repo::get(&mut conn, AccountId::new(999)).await.unwrap_err();
    assert!(matches!(err, db::Error::NotFound), "{err:?}");
}

#[sqlx::test]
async fn duplicate_active_name_conflicts_ignoring_case(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    repo::insert(&mut conn, &new_account("Visa", AccountKind::CreditCard))
        .await
        .unwrap();

    let err = repo::insert(&mut conn, &new_account("VISA", AccountKind::CreditCard))
        .await
        .unwrap_err();
    assert!(matches!(err, db::Error::Conflict(_)), "{err:?}");
}

#[sqlx::test]
async fn update_saves_changes_and_archived_names_can_be_reused(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let id = repo::insert(&mut conn, &new_account("Wallet", AccountKind::Cash))
        .await
        .unwrap();

    let mut account = repo::get(&mut conn, id).await.unwrap();
    account.name = Name::new("Old Wallet").unwrap();
    account.archived = true;
    repo::update(&mut conn, &account).await.unwrap();

    assert_eq!(repo::get(&mut conn, id).await.unwrap(), account);
    repo::insert(&mut conn, &new_account("Old Wallet", AccountKind::Cash))
        .await
        .unwrap();
}

#[sqlx::test]
async fn update_missing_is_not_found(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let id = repo::insert(&mut conn, &new_account("Savings", AccountKind::Savings))
        .await
        .unwrap();
    let mut account = repo::get(&mut conn, id).await.unwrap();
    account.id = AccountId::new(999);

    let err = repo::update(&mut conn, &account).await.unwrap_err();
    assert!(matches!(err, db::Error::NotFound), "{err:?}");
}

#[sqlx::test]
async fn list_active_is_sorted_and_skips_archived(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    for name in ["savings", "Checking", "Archived"] {
        repo::insert(&mut conn, &new_account(name, AccountKind::Checking))
            .await
            .unwrap();
    }
    sqlx::raw_sql("UPDATE accounts SET archived = 1 WHERE name = 'Archived'")
        .execute(&mut *conn)
        .await
        .unwrap();

    let names: Vec<String> = repo::list_active(&mut conn)
        .await
        .unwrap()
        .into_iter()
        .map(|a| a.name.to_string())
        .collect();
    assert_eq!(names, ["Checking", "savings"]);
}

#[sqlx::test]
async fn whitespace_name_in_database_is_corrupt(pool: SqlitePool) {
    // Passes the schema's CHECK (name <> '') but not Name::new.
    sqlx::raw_sql("INSERT INTO accounts (id, name, kind) VALUES (1, '   ', 'checking')")
        .execute(&pool)
        .await
        .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    let err = repo::get(&mut conn, AccountId::new(1)).await.unwrap_err();
    assert!(matches!(err, db::Error::Corrupt(_)), "{err:?}");
}
