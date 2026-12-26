use patina::{
    categories::{GroupKind, KindChangeError, NewCategory, NewCategoryGroup, repo},
    db,
    kernel::{CategoryGroupId, CategoryId, Name},
};
use sqlx::{SqliteConnection, SqlitePool};

async fn add_group(conn: &mut SqliteConnection, name: &str, kind: GroupKind) -> CategoryGroupId {
    let new = NewCategoryGroup {
        name: Name::new(name).unwrap(),
        kind,
    };
    repo::insert_group(conn, &new).await.unwrap()
}

async fn add_category(
    conn: &mut SqliteConnection,
    group_id: CategoryGroupId,
    name: &str,
) -> CategoryId {
    let new = NewCategory {
        group_id,
        name: Name::new(name).unwrap(),
    };
    repo::insert(conn, &new).await.unwrap()
}

#[sqlx::test]
async fn group_insert_then_get_round_trips(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let id = add_group(&mut conn, "Housing", GroupKind::Expense).await;

    let group = repo::get_group(&mut conn, id).await.unwrap();

    assert_eq!(group.id, id);
    assert_eq!(group.name.as_str(), "Housing");
    assert_eq!(group.kind, GroupKind::Expense);
    assert!(!group.archived);
}

#[sqlx::test]
async fn category_insert_then_get_round_trips(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let group_id = add_group(&mut conn, "Housing", GroupKind::Expense).await;
    let id = add_category(&mut conn, group_id, "Rent").await;

    let category = repo::get(&mut conn, id).await.unwrap();

    assert_eq!(category.id, id);
    assert_eq!(category.group_id, group_id);
    assert_eq!(category.name.as_str(), "Rent");
    assert!(!category.archived);
}

#[sqlx::test]
async fn category_names_are_unique_across_groups(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let income = add_group(&mut conn, "Income", GroupKind::Income).await;
    let expense = add_group(&mut conn, "Giving", GroupKind::Expense).await;
    add_category(&mut conn, income, "Gifts").await;

    let new = NewCategory {
        group_id: expense,
        name: Name::new("gifts").unwrap(),
    };
    let err = repo::insert(&mut conn, &new).await.unwrap_err();
    assert!(matches!(err, db::Error::Conflict(_)), "{err:?}");
}

#[sqlx::test]
async fn category_moves_between_groups_of_the_same_kind(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let housing = add_group(&mut tx, "Housing", GroupKind::Expense).await;
    let bills = add_group(&mut tx, "Bills", GroupKind::Expense).await;
    let id = add_category(&mut tx, housing, "Electric").await;

    let mut category = repo::get(&mut tx, id).await.unwrap();
    category.group_id = bills;
    repo::update(&mut tx, &category).await.unwrap();
    tx.commit().await.unwrap();

    let mut conn = pool.acquire().await.unwrap();
    assert_eq!(repo::get(&mut conn, id).await.unwrap().group_id, bills);
}

#[sqlx::test]
async fn category_cannot_move_to_a_group_of_another_kind(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let expense = add_group(&mut tx, "Giving", GroupKind::Expense).await;
    let income = add_group(&mut tx, "Income", GroupKind::Income).await;
    let id = add_category(&mut tx, expense, "Gifts").await;

    let mut category = repo::get(&mut tx, id).await.unwrap();
    category.group_id = income;
    let err = repo::update(&mut tx, &category).await.unwrap_err();

    let expected = KindChangeError {
        from: GroupKind::Expense,
        to: GroupKind::Income,
    };
    assert!(
        matches!(err, repo::UpdateError::KindChange(e) if e == expected),
        "{err:?}"
    );
    assert_eq!(repo::get(&mut tx, id).await.unwrap().group_id, expense);
}

#[sqlx::test]
async fn category_cannot_move_to_a_missing_group(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let group_id = add_group(&mut tx, "Housing", GroupKind::Expense).await;
    let id = add_category(&mut tx, group_id, "Rent").await;

    let mut category = repo::get(&mut tx, id).await.unwrap();
    category.group_id = CategoryGroupId::new(999);
    let err = repo::update(&mut tx, &category).await.unwrap_err();

    assert!(
        matches!(err, repo::UpdateError::Db(db::Error::NotFound)),
        "{err:?}"
    );
}

#[sqlx::test]
async fn update_missing_category_is_not_found(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let group_id = add_group(&mut tx, "Housing", GroupKind::Expense).await;
    let id = add_category(&mut tx, group_id, "Rent").await;

    let mut category = repo::get(&mut tx, id).await.unwrap();
    category.id = CategoryId::new(999);
    let err = repo::update(&mut tx, &category).await.unwrap_err();

    assert!(
        matches!(err, repo::UpdateError::Db(db::Error::NotFound)),
        "{err:?}"
    );
}

#[sqlx::test]
async fn group_update_saves_name_and_archived(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let id = add_group(&mut tx, "Fun", GroupKind::Expense).await;

    let mut group = repo::get_group(&mut tx, id).await.unwrap();
    group.name = Name::new("Entertainment").unwrap();
    group.archived = true;
    repo::update_group(&mut tx, &group).await.unwrap();

    assert_eq!(repo::get_group(&mut tx, id).await.unwrap(), group);
}

#[sqlx::test]
async fn group_kind_cannot_change(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    let id = add_group(&mut tx, "Side Gigs", GroupKind::Income).await;

    let mut group = repo::get_group(&mut tx, id).await.unwrap();
    group.kind = GroupKind::Expense;
    let err = repo::update_group(&mut tx, &group).await.unwrap_err();

    assert!(matches!(err, repo::UpdateError::KindChange(_)), "{err:?}");
    assert_eq!(
        repo::get_group(&mut tx, id).await.unwrap().kind,
        GroupKind::Income
    );
}

#[sqlx::test]
async fn list_all_puts_sorted_categories_in_sorted_groups(pool: SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    let old = add_group(&mut conn, "Old", GroupKind::Expense).await;
    let food = add_group(&mut conn, "Food", GroupKind::Expense).await;
    add_group(&mut conn, "Empty", GroupKind::Income).await;
    add_category(&mut conn, food, "restaurants").await;
    add_category(&mut conn, food, "Groceries").await;
    add_category(&mut conn, old, "Fax Machine").await;
    // Archived ones are included.
    sqlx::raw_sql(
        "UPDATE categories SET archived = 1 WHERE name = 'Groceries';
         UPDATE category_groups SET archived = 1 WHERE name = 'Old';",
    )
    .execute(&mut *conn)
    .await
    .unwrap();

    let all = repo::list_all(&mut conn).await.unwrap();
    let found: Vec<(&str, Vec<&str>)> = all
        .iter()
        .map(|entry| {
            let names = entry.categories.iter().map(|c| c.name.as_str()).collect();
            (entry.group.name.as_str(), names)
        })
        .collect();
    assert_eq!(
        found,
        [
            ("Empty", vec![]),
            ("Food", vec!["Groceries", "restaurants"]),
            ("Old", vec!["Fax Machine"]),
        ]
    );
}

#[sqlx::test]
async fn starter_set_is_added_only_when_there_are_no_groups(pool: SqlitePool) {
    let mut tx = db::begin_write(&pool).await.unwrap();
    repo::insert_starter_set(&mut tx).await.unwrap();
    let first = repo::list_all(&mut tx).await.unwrap();
    assert!(first.iter().all(|entry| !entry.categories.is_empty()));
    for kind in GroupKind::ALL {
        assert!(first.iter().any(|entry| entry.group.kind == kind), "{kind}");
    }

    repo::insert_starter_set(&mut tx).await.unwrap();
    assert_eq!(repo::list_all(&mut tx).await.unwrap(), first);
}

#[sqlx::test]
async fn whitespace_group_name_in_database_is_corrupt(pool: SqlitePool) {
    sqlx::raw_sql("INSERT INTO category_groups (id, name, kind) VALUES (1, '   ', 'expense')")
        .execute(&pool)
        .await
        .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    let err = repo::get_group(&mut conn, CategoryGroupId::new(1))
        .await
        .unwrap_err();
    assert!(matches!(err, db::Error::Corrupt(_)), "{err:?}");
}
