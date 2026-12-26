use patina::{
    accounts::{self, AccountKind, NewAccount},
    db,
    import::{
        Statement, file,
        repo::{self, ImportError},
    },
    kernel::{AccountId, CategoryId, ImportId, Money, Name},
    transactions::{self, Allocation, ArchivedError, Line, repo::SaveError},
};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};

const FILE: &str = include_str!("fixtures/BANK_NAME.csv");
const QFX: &str = include_str!("fixtures/BANK_NAME.qfx");

fn parse(file: &str) -> Statement {
    file::parse(file.as_bytes()).unwrap()
}

async fn add_account(conn: &mut SqliteConnection, name: &str) -> AccountId {
    let new = NewAccount {
        name: Name::new(name).unwrap(),
        kind: AccountKind::Checking,
    };
    accounts::repo::insert(conn, &new).await.unwrap()
}

async fn archive(conn: &mut SqliteConnection, id: AccountId) {
    let mut account = accounts::repo::get(conn, id).await.unwrap();
    account.archived = true;
    accounts::repo::update(conn, &account).await.unwrap();
}

/// Imports a file that must add something, and returns the import's ID.
async fn import(
    tx: &mut Transaction<'_, Sqlite>,
    account: AccountId,
    statement: &Statement,
) -> ImportId {
    let summary = repo::save(tx, account, statement, Some("export.csv"))
        .await
        .unwrap();
    summary.import_id.unwrap()
}

async fn count_transactions(conn: &mut SqliteConnection) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM transactions")
        .fetch_one(conn)
        .await
        .unwrap()
}

#[sqlx::test]
async fn imports_a_bank_name_file_uncategorized(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;

    let summary = repo::save(&mut tx, account, &parse(FILE), None)
        .await
        .unwrap();

    assert_eq!(summary.imported.len(), 5);
    assert!(summary.duplicates.is_empty());

    let txns = transactions::repo::list_for_account(&mut tx, account)
        .await
        .unwrap();
    let found: Vec<(String, &str, i64)> = txns
        .iter()
        .map(|t| {
            (
                t.date.to_string(),
                t.payee.as_str(),
                t.allocation.amount().cents(),
            )
        })
        .collect();
    let expected = [
        ("2026-11-30", "FAKE GROCER", -4_250),
        ("2026-11-30", "CORNER CAFE", -450),
        ("2026-11-30", "CORNER CAFE", -450),
        ("2026-12-01", "ACME PAYROLL", 150_000),
        ("2026-12-02", "CHECK", -10_000),
    ];
    assert_eq!(
        found,
        expected.map(|(date, payee, cents)| (date.to_owned(), payee, cents))
    );
    assert!(
        txns.iter()
            .all(|t| t.allocation.lines()[0].category_id.is_none())
    );
}

#[sqlx::test]
async fn overlapping_files_import_only_new_rows(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let other = add_account(&mut tx, "Other").await;
    repo::save(&mut tx, account, &parse(FILE), None)
        .await
        .unwrap();

    // A third coffee on the same day, plus everything from before.
    let coffee = r#""Fake Checking","11/30/2026","11/30/2026","","CORNER CAFE","-4.50","","CORNER CAFE SPRINGFIELD""#;
    let longer = parse(&format!("{FILE}{coffee}\n"));
    let summary = repo::save(&mut tx, account, &longer, None).await.unwrap();
    assert_eq!(summary.imported.len(), 1);
    assert_eq!(summary.duplicates, longer.rows()[..5]);

    // Keys are per account.
    let summary = repo::save(&mut tx, other, &longer, None).await.unwrap();
    assert_eq!(summary.imported.len(), 6);
}

#[sqlx::test]
async fn edited_and_deleted_transactions_are_not_imported_again(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let other = add_account(&mut tx, "Other").await;
    let ids = repo::save(&mut tx, account, &parse(FILE), None)
        .await
        .unwrap()
        .imported;

    let mut txn = transactions::repo::get(&mut tx, ids[0]).await.unwrap();
    txn.account_id = other;
    txn.payee = "Groceries".to_owned();
    txn.allocation = Allocation::single(Money::from_cents(-1), None);
    transactions::repo::update(&mut tx, &txn).await.unwrap();
    transactions::repo::delete(&mut tx, ids[1]).await.unwrap();

    let summary = repo::save(&mut tx, account, &parse(FILE), None)
        .await
        .unwrap();
    assert!(summary.imported.is_empty());
    assert_eq!(summary.duplicates.len(), 5);
}

#[sqlx::test]
async fn archived_account_rejects_the_import(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let id = add_account(&mut tx, "Checking").await;
    archive(&mut tx, id).await;

    let err = repo::save(&mut tx, id, &parse(FILE), None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ImportError::Save(SaveError::Archived(ArchivedError::Account(a))) if a == id),
        "{err:?}"
    );
}

#[sqlx::test]
async fn qfx_ids_recognize_a_row_whose_payee_changed(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;

    let summary = repo::save(&mut tx, account, &parse(QFX), None)
        .await
        .unwrap();
    assert_eq!(summary.imported.len(), 5);

    let revised = parse(&QFX.replace("ACME PAYROLL", "ACME CORP"));
    let summary = repo::save(&mut tx, account, &revised, None).await.unwrap();
    assert!(summary.imported.is_empty());
    assert_eq!(summary.duplicates.len(), 5);
}

#[sqlx::test]
async fn an_account_accepts_only_one_file_format(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    for (name, first, second) in [("One", FILE, QFX), ("Two", QFX, FILE)] {
        let account = add_account(&mut tx, name).await;
        repo::save(&mut tx, account, &parse(first), None)
            .await
            .unwrap();

        let err = repo::save(&mut tx, account, &parse(second), None)
            .await
            .unwrap_err();
        assert!(matches!(err, ImportError::OtherFormat), "{name}: {err:?}");
    }
}

#[sqlx::test]
async fn an_undone_import_can_go_into_the_right_account(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let wrong = add_account(&mut tx, "Wrong").await;
    let right = add_account(&mut tx, "Right").await;
    let id = import(&mut tx, wrong, &parse(FILE)).await;

    repo::undo(&mut tx, id).await.unwrap();
    assert_eq!(count_transactions(&mut tx).await, 0);
    assert!(repo::list(&mut tx).await.unwrap().is_empty());

    // The wrong account forgot the file too, so it can still get it later.
    for account in [right, wrong] {
        let summary = repo::save(&mut tx, account, &parse(FILE), None)
            .await
            .unwrap();
        assert_eq!(summary.imported.len(), 5);
    }
}

#[sqlx::test]
async fn undoing_leaves_other_imports_alone(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let first = import(&mut tx, account, &parse(FILE)).await;

    // The second file has the first one's five rows and a new one.
    let extra = r#""Fake Checking","12/03/2026","12/03/2026","","BOOKSHOP","-20.00","","BOOKSHOP""#;
    let longer = parse(&format!("{FILE}{extra}\n"));
    let second = import(&mut tx, account, &longer).await;

    repo::undo(&mut tx, first).await.unwrap();

    let left = transactions::repo::list_for_account(&mut tx, account)
        .await
        .unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].payee, "BOOKSHOP");
    let imports = repo::list(&mut tx).await.unwrap();
    assert_eq!(imports.len(), 1);
    assert_eq!(imports[0].id, second);

    // The later file brings back what it had skipped.
    let summary = repo::save(&mut tx, account, &longer, None).await.unwrap();
    assert_eq!(summary.imported.len(), 5);
    assert_eq!(summary.duplicates.len(), 1);
}

#[sqlx::test]
async fn undoing_deletes_changed_transactions_too(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let other = add_account(&mut tx, "Other").await;
    sqlx::raw_sql(
        "INSERT INTO category_groups (id, name, kind) VALUES (1, 'Food', 'expense');
         INSERT INTO categories (id, group_id, name) VALUES (1, 1, 'Groceries');",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let summary = repo::save(&mut tx, account, &parse(FILE), None)
        .await
        .unwrap();
    let id = summary.import_id.unwrap();
    let ids = summary.imported;
    assert_eq!(repo::count_changed(&mut tx, id).await.unwrap(), 0);

    let mut categorized = transactions::repo::get(&mut tx, ids[0]).await.unwrap();
    categorized.allocation =
        Allocation::single(categorized.allocation.amount(), Some(CategoryId::new(1)));
    transactions::repo::update(&mut tx, &categorized)
        .await
        .unwrap();

    let mut split = transactions::repo::get(&mut tx, ids[1]).await.unwrap();
    let lines = [-400, -50].map(|cents| Line {
        amount: Money::from_cents(cents),
        category_id: None,
    });
    split.allocation = Allocation::split(Money::from_cents(-450), lines.to_vec()).unwrap();
    transactions::repo::update(&mut tx, &split).await.unwrap();

    let mut moved = transactions::repo::get(&mut tx, ids[2]).await.unwrap();
    moved.account_id = other;
    transactions::repo::update(&mut tx, &moved).await.unwrap();

    transactions::repo::delete(&mut tx, ids[3]).await.unwrap();

    let import = repo::get(&mut tx, id).await.unwrap();
    assert_eq!((import.added, import.remaining), (5, 4));
    assert_eq!(repo::count_changed(&mut tx, id).await.unwrap(), 3);

    repo::undo(&mut tx, id).await.unwrap();
    assert_eq!(count_transactions(&mut tx).await, 0);
}

#[sqlx::test]
async fn an_import_into_an_archived_account_can_be_undone(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let id = import(&mut tx, account, &parse(FILE)).await;
    archive(&mut tx, account).await;

    repo::undo(&mut tx, id).await.unwrap();
    assert_eq!(count_transactions(&mut tx).await, 0);
}

#[sqlx::test]
async fn an_import_that_adds_nothing_is_not_recorded(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let id = import(&mut tx, account, &parse(FILE)).await;

    let summary = repo::save(&mut tx, account, &parse(FILE), None)
        .await
        .unwrap();
    assert_eq!(summary.import_id, None);

    let imports = repo::list(&mut tx).await.unwrap();
    assert_eq!(imports.len(), 1);
    assert_eq!(imports[0].id, id);
    assert_eq!(imports[0].file_name.as_deref(), Some("export.csv"));
    assert!(imports[0].imported_at.is_some());
}

#[sqlx::test]
async fn an_account_accepts_another_format_once_every_import_is_undone(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let id = import(&mut tx, account, &parse(FILE)).await;

    repo::undo(&mut tx, id).await.unwrap();

    let summary = repo::save(&mut tx, account, &parse(QFX), None)
        .await
        .unwrap();
    assert_eq!(summary.imported.len(), 5);
}

#[sqlx::test]
async fn an_undone_import_keeps_its_id_to_itself(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let undone = import(&mut tx, account, &parse(FILE)).await;
    repo::undo(&mut tx, undone).await.unwrap();

    // An undo page left open must not undo the next import instead.
    let next = import(&mut tx, account, &parse(FILE)).await;
    assert_ne!(next, undone);
    let err = repo::undo(&mut tx, undone).await.unwrap_err();
    assert!(matches!(err, db::Error::NotFound), "{err:?}");
    assert_eq!(count_transactions(&mut tx).await, 5);
}
