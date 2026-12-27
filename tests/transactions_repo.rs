use chrono::NaiveDate;
use patina::{
    accounts::{self, AccountKind, NewAccount},
    categories::{self, GroupKind, NewCategory, NewCategoryGroup},
    db,
    kernel::{AccountId, CategoryId, Money, Name, TransactionId, YearMonth},
    transactions::{
        Allocation, ArchivedError, Line, NewTransaction,
        repo::{self, SaveError},
    },
};
use sqlx::{SqliteConnection, SqlitePool};

struct Setup {
    checking: AccountId,
    savings: AccountId,
    groceries: CategoryId,
    household: CategoryId,
}

async fn setup(conn: &mut SqliteConnection) -> Setup {
    let account = |name: &str| NewAccount {
        name: Name::new(name).unwrap(),
        kind: AccountKind::Checking,
    };
    let checking = accounts::repo::insert(conn, &account("Checking"))
        .await
        .unwrap();
    let savings = accounts::repo::insert(conn, &account("Savings"))
        .await
        .unwrap();

    let group = NewCategoryGroup {
        name: Name::new("Living").unwrap(),
        kind: GroupKind::Expense,
    };
    let group_id = categories::repo::insert_group(conn, &group).await.unwrap();
    let category = |name: &str| NewCategory {
        group_id,
        name: Name::new(name).unwrap(),
    };
    let groceries = categories::repo::insert(conn, &category("Groceries"))
        .await
        .unwrap();
    let household = categories::repo::insert(conn, &category("Household"))
        .await
        .unwrap();

    Setup {
        checking,
        savings,
        groceries,
        household,
    }
}

fn cents(value: i64) -> Money {
    Money::from_cents(value)
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn line(amount: i64, category_id: Option<CategoryId>) -> Line {
    Line {
        amount: cents(amount),
        category_id,
    }
}

fn new_txn(account_id: AccountId, on: NaiveDate, allocation: Allocation) -> NewTransaction {
    NewTransaction {
        account_id,
        date: on,
        payee: "Grocer".to_owned(),
        allocation,
    }
}

#[sqlx::test]
async fn insert_then_get_round_trips(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let new = new_txn(
        s.checking,
        date(2026, 10, 3),
        Allocation::single(cents(-4_250), Some(s.groceries)),
    );

    let id = repo::insert(&mut tx, &new).await.unwrap();
    let txn = repo::get(&mut tx, id).await.unwrap();

    assert_eq!(txn.id, id);
    assert_eq!(txn.account_id, new.account_id);
    assert_eq!(txn.date, new.date);
    assert_eq!(txn.payee, new.payee);
    assert_eq!(txn.allocation, new.allocation);
}

#[sqlx::test]
async fn split_lines_keep_their_order(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let lines = vec![
        line(-3_000, Some(s.household)),
        line(-6_000, None),
        line(-1_000, Some(s.groceries)),
    ];
    let allocation = Allocation::split(cents(-10_000), lines).unwrap();
    let new = new_txn(s.checking, date(2026, 10, 3), allocation);

    let id = repo::insert(&mut tx, &new).await.unwrap();

    assert_eq!(
        repo::get(&mut tx, id).await.unwrap().allocation,
        new.allocation
    );
}

#[sqlx::test]
async fn update_saves_fields_and_replaces_lines(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let lines = vec![
        line(-6_000, Some(s.groceries)),
        line(-4_000, Some(s.household)),
    ];
    let allocation = Allocation::split(cents(-10_000), lines).unwrap();
    let id = repo::insert(&mut tx, &new_txn(s.checking, date(2026, 10, 3), allocation))
        .await
        .unwrap();

    let mut txn = repo::get(&mut tx, id).await.unwrap();
    txn.account_id = s.savings;
    txn.date = date(2026, 10, 4);
    txn.payee = "Market".to_owned();
    txn.allocation = Allocation::single(cents(-9_500), Some(s.household));
    repo::update(&mut tx, &txn).await.unwrap();

    assert_eq!(repo::get(&mut tx, id).await.unwrap(), txn);
    let stored_lines: i64 =
        sqlx::query_scalar("SELECT count(*) FROM transaction_lines WHERE transaction_id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(stored_lines, 1);
}

#[sqlx::test]
async fn update_missing_is_not_found(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let new = new_txn(
        s.checking,
        date(2026, 10, 3),
        Allocation::single(cents(-100), None),
    );
    let id = repo::insert(&mut tx, &new).await.unwrap();

    let mut txn = repo::get(&mut tx, id).await.unwrap();
    txn.id = TransactionId::new(999);
    let err = repo::update(&mut tx, &txn).await.unwrap_err();
    assert!(matches!(err, SaveError::Db(db::Error::NotFound)), "{err:?}");
}

#[sqlx::test]
async fn delete_removes_the_transaction_and_its_lines(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let allocation =
        Allocation::split(cents(-300), vec![line(-100, None), line(-200, None)]).unwrap();
    let id = repo::insert(&mut tx, &new_txn(s.checking, date(2026, 10, 3), allocation))
        .await
        .unwrap();

    repo::delete(&mut tx, id).await.unwrap();

    let err = repo::get(&mut tx, id).await.unwrap_err();
    assert!(matches!(err, db::Error::NotFound), "{err:?}");
    let stored_lines: i64 = sqlx::query_scalar("SELECT count(*) FROM transaction_lines")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(stored_lines, 0);

    let err = repo::delete(&mut tx, id).await.unwrap_err();
    assert!(matches!(err, db::Error::NotFound), "{err:?}");
}

#[sqlx::test]
async fn insert_with_unknown_references_is_not_found(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let unknown_category = Allocation::single(cents(-100), Some(CategoryId::new(999)));
    let uncategorized = Allocation::single(cents(-100), None);

    for (account_id, allocation) in [
        (s.checking, unknown_category),
        (AccountId::new(999), uncategorized),
    ] {
        let new = new_txn(account_id, date(2026, 10, 3), allocation);
        let err = repo::insert(&mut tx, &new).await.unwrap_err();
        assert!(matches!(err, SaveError::Db(db::Error::NotFound)), "{err:?}");
    }
}

#[sqlx::test]
async fn list_in_month_includes_only_that_month_in_date_order(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    for on in [
        date(2026, 10, 31),
        date(2026, 9, 30),
        date(2026, 11, 1),
        date(2026, 10, 1),
    ] {
        let allocation = Allocation::single(cents(-100), None);
        repo::insert(&mut tx, &new_txn(s.checking, on, allocation))
            .await
            .unwrap();
    }

    let dates: Vec<NaiveDate> = repo::list_in_month(&mut tx, YearMonth::new(2026, 10).unwrap())
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.date)
        .collect();
    assert_eq!(dates, [date(2026, 10, 1), date(2026, 10, 31)]);
}

#[sqlx::test]
async fn list_for_account_assembles_adjacent_splits(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let first = Allocation::split(
        cents(-500),
        vec![line(-200, Some(s.groceries)), line(-300, None)],
    )
    .unwrap();
    let second = Allocation::split(
        cents(-700),
        vec![line(-700, Some(s.household)), line(0, None)],
    )
    .unwrap();
    let on = date(2026, 10, 3);
    repo::insert(&mut tx, &new_txn(s.checking, on, first.clone()))
        .await
        .unwrap();
    repo::insert(&mut tx, &new_txn(s.checking, on, second.clone()))
        .await
        .unwrap();
    let other = Allocation::single(cents(-100), None);
    repo::insert(&mut tx, &new_txn(s.savings, on, other))
        .await
        .unwrap();

    let allocations: Vec<Allocation> = repo::list_for_account(&mut tx, s.checking)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.allocation)
        .collect();
    assert_eq!(allocations, [first, second]);
}

#[sqlx::test]
async fn list_uncategorized_loads_every_line_of_a_split(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let part = Allocation::split(
        cents(-500),
        vec![line(-200, Some(s.groceries)), line(-300, None)],
    )
    .unwrap();
    let none = Allocation::single(cents(-100), None);
    let all = Allocation::single(cents(-700), Some(s.household));
    for (on, allocation) in [
        (date(2026, 10, 3), &part),
        (date(2025, 1, 31), &none),
        (date(2026, 10, 4), &all),
    ] {
        repo::insert(&mut tx, &new_txn(s.checking, on, allocation.clone()))
            .await
            .unwrap();
    }

    let allocations: Vec<Allocation> = repo::list_uncategorized(&mut tx)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.allocation)
        .collect();
    assert_eq!(allocations, [none, part]);
}

#[sqlx::test]
async fn unbalanced_lines_in_database_are_corrupt(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let s = setup(&mut conn).await;
    sqlx::query(
        "INSERT INTO transactions (id, account_id, posted_on, payee, amount)
         VALUES (1, ?, '2026-10-03', 'Grocer', -1000)",
    )
    .bind(s.checking)
    .execute(&mut *conn)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO transaction_lines (transaction_id, position, amount)
         VALUES (1, 0, -600), (1, 1, -300)",
    )
    .execute(&mut *conn)
    .await
    .unwrap();

    let err = repo::get(&mut conn, TransactionId::new(1))
        .await
        .unwrap_err();
    assert!(matches!(err, db::Error::Corrupt(_)), "{err:?}");
}

#[sqlx::test]
async fn transaction_without_lines_is_corrupt_not_missing(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let s = setup(&mut conn).await;
    sqlx::query(
        "INSERT INTO transactions (account_id, posted_on, payee, amount)
         VALUES (?, '2026-10-03', 'Grocer', -1000)",
    )
    .bind(s.checking)
    .execute(&mut *conn)
    .await
    .unwrap();

    let err = repo::list_in_month(&mut conn, YearMonth::new(2026, 10).unwrap())
        .await
        .unwrap_err();
    assert!(matches!(err, db::Error::Corrupt(_)), "{err:?}");
}

async fn archive_account(conn: &mut SqliteConnection, id: AccountId) {
    let mut account = accounts::repo::get(conn, id).await.unwrap();
    account.archived = true;
    accounts::repo::update(conn, &account).await.unwrap();
}

async fn archive_category(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, id: CategoryId) {
    let mut category = categories::repo::get(tx, id).await.unwrap();
    category.archived = true;
    categories::repo::update(tx, &category).await.unwrap();
}

#[track_caller]
fn assert_archived(err: SaveError, expected: ArchivedError) {
    assert!(
        matches!(err, SaveError::Archived(e) if e == expected),
        "{err:?}"
    );
}

#[sqlx::test]
async fn insert_rejects_archived_references(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    archive_account(&mut tx, s.savings).await;
    archive_category(&mut tx, s.groceries).await;
    let on = date(2026, 10, 3);

    let new = new_txn(s.savings, on, Allocation::single(cents(-100), None));
    let err = repo::insert(&mut tx, &new).await.unwrap_err();
    assert_archived(err, ArchivedError::Account(s.savings));

    let allocation = Allocation::single(cents(-100), Some(s.groceries));
    let new = new_txn(s.checking, on, allocation);
    let err = repo::insert(&mut tx, &new).await.unwrap_err();
    assert_archived(err, ArchivedError::Category(s.groceries));
}

#[sqlx::test]
async fn insert_rejects_categories_of_an_archived_group(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let category = categories::repo::get(&mut tx, s.groceries).await.unwrap();
    let mut group = categories::repo::get_group(&mut tx, category.group_id)
        .await
        .unwrap();
    group.archived = true;
    categories::repo::update_group(&mut tx, &group)
        .await
        .unwrap();

    let allocation = Allocation::single(cents(-100), Some(s.groceries));
    let new = new_txn(s.checking, date(2026, 10, 3), allocation);
    let err = repo::insert(&mut tx, &new).await.unwrap_err();
    assert_archived(err, ArchivedError::Category(s.groceries));
}

#[sqlx::test]
async fn update_keeps_archived_references_already_in_use(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let allocation = Allocation::single(cents(-1_000), Some(s.groceries));
    let new = new_txn(s.checking, date(2026, 10, 3), allocation);
    let id = repo::insert(&mut tx, &new).await.unwrap();
    archive_account(&mut tx, s.checking).await;
    archive_category(&mut tx, s.groceries).await;

    // Still loads, and can be edited and split without dropping the category.
    let mut txn = repo::get(&mut tx, id).await.unwrap();
    txn.payee = "Market".to_owned();
    let lines = vec![line(-400, Some(s.household)), line(-600, Some(s.groceries))];
    txn.allocation = Allocation::split(cents(-1_000), lines).unwrap();
    repo::update(&mut tx, &txn).await.unwrap();

    assert_eq!(repo::get(&mut tx, id).await.unwrap(), txn);
}

#[sqlx::test]
async fn update_rejects_newly_picked_archived_references(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let s = setup(&mut tx).await;
    let allocation = Allocation::single(cents(-1_000), Some(s.groceries));
    let new = new_txn(s.checking, date(2026, 10, 3), allocation);
    let id = repo::insert(&mut tx, &new).await.unwrap();
    archive_account(&mut tx, s.savings).await;
    archive_category(&mut tx, s.household).await;
    let stored = repo::get(&mut tx, id).await.unwrap();

    let mut txn = stored.clone();
    txn.account_id = s.savings;
    let err = repo::update(&mut tx, &txn).await.unwrap_err();
    assert_archived(err, ArchivedError::Account(s.savings));

    let mut txn = stored.clone();
    txn.allocation = Allocation::single(cents(-1_000), Some(s.household));
    let err = repo::update(&mut tx, &txn).await.unwrap_err();
    assert_archived(err, ArchivedError::Category(s.household));

    assert_eq!(repo::get(&mut tx, id).await.unwrap(), stored);
}
