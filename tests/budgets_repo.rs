use patina::{
    budgets::{Applies, Figures, History, repo},
    db,
    import::{self, file},
    kernel::{AccountId, CategoryId, Money, YearMonth},
};
use sqlx::SqlitePool;

const FUEL: CategoryId = CategoryId::new(1);
const REPAIRS: CategoryId = CategoryId::new(2);
const PAYCHECKS: CategoryId = CategoryId::new(3);

const QFX: &str = include_str!("fixtures/BANK_NAME.qfx");

fn ym(text: &str) -> YearMonth {
    text.parse().unwrap()
}

fn dollars(amount: i64) -> Money {
    Money::from_cents(amount * 100)
}

async fn seed(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (1, 'Checking', 'checking');
         INSERT INTO category_groups (id, name, kind) VALUES
             (1, 'Car', 'expense'), (2, 'Income', 'income');
         INSERT INTO categories (id, group_id, name) VALUES
             (1, 1, 'Fuel'), (2, 1, 'Repairs'), (3, 2, 'Paychecks');",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Adds a transaction with one line for each amount, in cents.
async fn add(pool: &SqlitePool, date: &str, lines: &[(i64, Option<i64>)]) {
    let total: i64 = lines.iter().map(|(amount, _)| amount).sum();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO transactions (account_id, posted_on, payee, amount)
         VALUES (1, ?, 'X', ?) RETURNING id",
    )
    .bind(date)
    .bind(total)
    .fetch_one(pool)
    .await
    .unwrap();
    for (position, (amount, category)) in (0_i64..).zip(lines) {
        sqlx::query("INSERT INTO transaction_lines VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(position)
            .bind(amount)
            .bind(category)
            .execute(pool)
            .await
            .unwrap();
    }
}

async fn set(pool: &SqlitePool, id: CategoryId, month: &str, amount: Option<i64>, for_: Applies) {
    let mut tx = db::begin_write(pool).await.unwrap();
    repo::set_amount(&mut tx, id, ym(month), amount.map(dollars), for_)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn start(pool: &SqlitePool, month: &str, amount: i64, replaces: Option<&str>) {
    let mut tx = db::begin_write(pool).await.unwrap();
    repo::start_carry_over(
        &mut tx,
        REPAIRS,
        ym(month),
        dollars(amount),
        replaces.map(ym),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn stop(pool: &SqlitePool, month: &str) {
    let mut tx = db::begin_write(pool).await.unwrap();
    repo::stop_carry_over(&mut tx, REPAIRS, ym(month))
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn history(pool: &SqlitePool, id: CategoryId, month: &str) -> History {
    let mut conn = pool.acquire().await.unwrap();
    let mut histories = repo::load(&mut conn, ym(month)).await.unwrap();
    histories.remove(&id).unwrap_or_default()
}

async fn figures(pool: &SqlitePool, id: CategoryId, month: &str) -> Figures {
    history(pool, id, month).await.figures(ym(month))
}

async fn carried(pool: &SqlitePool, month: &str) -> Option<Money> {
    figures(pool, REPAIRS, month).await.carried
}

#[sqlx::test]
async fn amounts_apply_onward_or_to_one_month(pool: SqlitePool) {
    seed(&pool).await;
    set(&pool, FUEL, "2026-11", Some(100), Applies::Onward).await;
    set(&pool, FUEL, "2026-12", Some(300), Applies::OneMonth).await;
    // A later change to the ordinary amount isn't undone after December.
    set(&pool, FUEL, "2026-11", Some(120), Applies::Onward).await;

    for (month, expected) in [
        ("2026-10", None),
        ("2026-11", Some(120)),
        ("2026-12", Some(300)),
        ("2027-01", Some(120)),
    ] {
        let budget = figures(&pool, FUEL, month).await.budget;
        assert_eq!(budget, expected.map(dollars), "{month}");
    }

    // Onward from December replaces the amount for December only.
    set(&pool, FUEL, "2026-12", None, Applies::Onward).await;
    assert_eq!(figures(&pool, FUEL, "2026-12").await.budget, None);
    assert_eq!(figures(&pool, FUEL, "2027-01").await.budget, None);
}

#[sqlx::test]
async fn counts_refunds_splits_and_income_with_the_right_sign(pool: SqlitePool) {
    seed(&pool).await;
    add(&pool, "2026-11-30", &[(-999, Some(1))]).await;
    add(&pool, "2026-12-01", &[(-5_000, Some(1))]).await;
    add(&pool, "2026-12-31", &[(2_000, Some(1))]).await; // A refund.
    add(
        &pool,
        "2026-12-10",
        &[(-700, Some(1)), (-300, Some(2)), (-100, None)],
    )
    .await;
    add(&pool, "2026-12-15", &[(150_000, Some(3))]).await;
    add(&pool, "2026-12-16", &[(400, None)]).await;
    add(&pool, "2027-01-01", &[(-888, Some(1))]).await;

    let actual = async |id| figures(&pool, id, "2026-12").await.actual.cents();
    assert_eq!(actual(FUEL).await, 3_700);
    assert_eq!(actual(REPAIRS).await, 300);
    assert_eq!(actual(PAYCHECKS).await, 150_000);

    let mut conn = pool.acquire().await.unwrap();
    let found = repo::uncategorized(&mut conn, ym("2026-12")).await.unwrap();
    assert_eq!(found.count, 2);
    assert_eq!(found.money_out, Money::from_cents(100));
    assert_eq!(found.money_in, Money::from_cents(400));
    let none = repo::uncategorized(&mut conn, ym("2027-01")).await.unwrap();
    assert_eq!((none.count, none.money_out), (0, Money::ZERO));
}

#[sqlx::test]
async fn older_transactions_dont_change_carry_over_but_later_ones_do(pool: SqlitePool) {
    seed(&pool).await;
    set(&pool, REPAIRS, "2026-12", Some(100), Applies::Onward).await;
    start(&pool, "2026-12", 240, None).await;
    assert_eq!(carried(&pool, "2027-02").await, Some(dollars(440)));

    add(&pool, "2026-11-30", &[(-190_000, Some(2))]).await;
    assert_eq!(carried(&pool, "2027-02").await, Some(dollars(440)));

    add(&pool, "2026-12-01", &[(-50_000, Some(2))]).await;
    assert_eq!(carried(&pool, "2026-12").await, Some(dollars(240)));
    assert_eq!(carried(&pool, "2027-01").await, Some(dollars(-160)));
    assert_eq!(carried(&pool, "2027-02").await, Some(dollars(-60)));

    // Recategorizing it takes it out again.
    sqlx::raw_sql("UPDATE transaction_lines SET category_id = 1 WHERE transaction_id = 2")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(carried(&pool, "2027-02").await, Some(dollars(440)));
}

#[sqlx::test]
async fn undoing_an_import_changes_later_carry_over(pool: SqlitePool) {
    seed(&pool).await;
    sqlx::raw_sql("INSERT INTO category_rules (pattern, category_id) VALUES ('fake grocer', 2)")
        .execute(&pool)
        .await
        .unwrap();
    set(&pool, REPAIRS, "2026-11", Some(100), Applies::Onward).await;
    start(&pool, "2026-11", 0, None).await;

    let mut tx = db::begin_write(&pool).await.unwrap();
    let statement = file::parse(QFX.as_bytes()).unwrap();
    let summary = import::repo::save(&mut tx, AccountId::new(1), &statement, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        carried(&pool, "2026-12").await,
        Some(Money::from_cents(5_750))
    );

    let mut tx = db::begin_write(&pool).await.unwrap();
    import::repo::undo(&mut tx, summary.import_id.unwrap())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(carried(&pool, "2026-12").await, Some(dollars(100)));
}

#[sqlx::test]
async fn stopping_and_starting_again_keeps_earlier_months(pool: SqlitePool) {
    seed(&pool).await;
    set(&pool, REPAIRS, "2027-01", Some(60), Applies::Onward).await;
    start(&pool, "2027-01", 0, None).await;
    stop(&pool, "2027-04").await;
    start(&pool, "2027-06", 25, None).await;
    for (month, expected) in [
        ("2027-03", Some(120)),
        ("2027-04", None),
        ("2027-05", None),
        ("2027-06", Some(25)),
        ("2027-07", Some(85)),
    ] {
        assert_eq!(carried(&pool, month).await, expected.map(dollars));
    }

    // A change replaces every later one.
    stop(&pool, "2027-02").await;
    assert_eq!(carried(&pool, "2027-01").await, Some(Money::ZERO));
    assert_eq!(carried(&pool, "2027-07").await, None);
}

#[sqlx::test]
async fn a_start_can_be_moved_either_way(pool: SqlitePool) {
    seed(&pool).await;
    start(&pool, "2027-01", 10, None).await;

    start(&pool, "2027-03", 30, Some("2027-01")).await;
    assert_eq!(carried(&pool, "2027-02").await, None);
    assert_eq!(carried(&pool, "2027-03").await, Some(dollars(30)));

    start(&pool, "2026-11", 5, Some("2027-03")).await;
    assert_eq!(carried(&pool, "2026-11").await, Some(dollars(5)));
    assert_eq!(carried(&pool, "2027-03").await, Some(dollars(5)));
}

#[sqlx::test]
async fn the_schema_refuses_bad_months_and_negative_budgets(pool: SqlitePool) {
    seed(&pool).await;
    for (month, amount) in [
        ("2026-13", 1),
        ("2026-1", 1),
        ("2026-01-01", 1),
        ("", 1),
        ("2026-01", -1),
    ] {
        let result = sqlx::query("INSERT INTO budget_amounts VALUES (1, ?, 0, ?)")
            .bind(month)
            .bind(amount)
            .execute(&pool)
            .await;
        assert!(result.is_err(), "{month:?} {amount}");
    }
}
