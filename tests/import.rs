use patina::{
    accounts::{self, AccountKind, NewAccount},
    db,
    import::{
        Statement, file,
        repo::{self, ImportError},
    },
    kernel::{AccountId, Money, Name},
    transactions::{self, ArchivedError, repo::SaveError},
};
use sqlx::{SqliteConnection, SqlitePool};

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

#[sqlx::test]
async fn imports_a_bank_name_file_uncategorized(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;

    let summary = repo::save(&mut tx, account, &parse(FILE)).await.unwrap();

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
    repo::save(&mut tx, account, &parse(FILE)).await.unwrap();

    // A third coffee on the same day, plus everything from before.
    let coffee = r#""Fake Checking","11/30/2026","11/30/2026","","CORNER CAFE","-4.50","","CORNER CAFE SPRINGFIELD""#;
    let longer = parse(&format!("{FILE}{coffee}\n"));
    let summary = repo::save(&mut tx, account, &longer).await.unwrap();
    assert_eq!(summary.imported.len(), 1);
    assert_eq!(summary.duplicates, longer.rows()[..5]);

    // Keys are per account.
    let summary = repo::save(&mut tx, other, &longer).await.unwrap();
    assert_eq!(summary.imported.len(), 6);
}

#[sqlx::test]
async fn edited_and_deleted_transactions_are_not_imported_again(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;
    let other = add_account(&mut tx, "Other").await;
    let ids = repo::save(&mut tx, account, &parse(FILE))
        .await
        .unwrap()
        .imported;

    let mut txn = transactions::repo::get(&mut tx, ids[0]).await.unwrap();
    txn.account_id = other;
    txn.payee = "Groceries".to_owned();
    txn.allocation = transactions::Allocation::single(Money::from_cents(-1), None);
    transactions::repo::update(&mut tx, &txn).await.unwrap();
    transactions::repo::delete(&mut tx, ids[1]).await.unwrap();

    let summary = repo::save(&mut tx, account, &parse(FILE)).await.unwrap();
    assert!(summary.imported.is_empty());
    assert_eq!(summary.duplicates.len(), 5);
}

#[sqlx::test]
async fn archived_account_rejects_the_import(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let id = add_account(&mut tx, "Checking").await;
    let mut account = accounts::repo::get(&mut tx, id).await.unwrap();
    account.archived = true;
    accounts::repo::update(&mut tx, &account).await.unwrap();

    let err = repo::save(&mut tx, id, &parse(FILE)).await.unwrap_err();
    assert!(
        matches!(err, ImportError::Save(SaveError::Archived(ArchivedError::Account(a))) if a == id),
        "{err:?}"
    );
}

#[sqlx::test]
async fn qfx_ids_recognize_a_row_whose_payee_changed(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let account = add_account(&mut tx, "Checking").await;

    let summary = repo::save(&mut tx, account, &parse(QFX)).await.unwrap();
    assert_eq!(summary.imported.len(), 5);

    let revised = parse(&QFX.replace("ACME PAYROLL", "ACME CORP"));
    let summary = repo::save(&mut tx, account, &revised).await.unwrap();
    assert!(summary.imported.is_empty());
    assert_eq!(summary.duplicates.len(), 5);
}

#[sqlx::test]
async fn an_account_accepts_only_one_file_format(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    for (name, first, second) in [("One", FILE, QFX), ("Two", QFX, FILE)] {
        let account = add_account(&mut tx, name).await;
        repo::save(&mut tx, account, &parse(first)).await.unwrap();

        let err = repo::save(&mut tx, account, &parse(second))
            .await
            .unwrap_err();
        assert!(matches!(err, ImportError::OtherFormat), "{name}: {err:?}");
    }
}
