mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use patina::{
    db,
    import::{self, file},
    kernel::{AccountId, CategoryId},
    rules::{NewRule, Pattern, repo},
};
use sqlx::SqlitePool;

const FILE: &str = include_str!("fixtures/BANK_NAME.csv");

/// An account, active and archived categories, and transactions with and
/// without a category. Number 4 is split.
async fn seed(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (1, 'Checking', 'checking');
         INSERT INTO category_groups (id, name, kind, archived) VALUES
             (1, 'Food', 'expense', 0), (2, 'Old', 'expense', 1);
         INSERT INTO categories (id, group_id, name, archived) VALUES
             (1, 1, 'Coffee Shops', 0), (2, 1, 'Restaurants', 0), (3, 1, 'Takeout', 1),
             (4, 2, 'In An Old Group', 0);
         INSERT INTO transactions (id, account_id, posted_on, payee, amount) VALUES
             (1, 1, '2026-11-30', 'Corner Cafe #12', -450),
             (2, 1, '2026-12-01', 'CORNER CAFE #7', -500),
             (3, 1, '2026-12-02', 'GROCER', -4250),
             (4, 1, '2026-12-03', 'CORNER CAFE #7', -900);
         INSERT INTO transaction_lines (transaction_id, position, amount, category_id) VALUES
             (1, 0, -450, NULL), (2, 0, -500, 2), (3, 0, -4250, NULL),
             (4, 0, -400, NULL), (4, 1, -500, NULL);",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn add_rule(pool: &SqlitePool, pattern: &str, category_id: i64) {
    let new = NewRule {
        pattern: Pattern::new(pattern).unwrap(),
        category_id: CategoryId::new(category_id),
    };
    let mut conn = pool.acquire().await.unwrap();
    repo::insert(&mut conn, &new).await.unwrap();
}

/// The category of each transaction's first line, by transaction.
async fn categories(pool: &SqlitePool) -> Vec<Option<i64>> {
    sqlx::query_scalar(
        "SELECT category_id FROM transaction_lines WHERE position = 0 ORDER BY transaction_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn count_rules(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM category_rules")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn post(pool: &SqlitePool, uri: &str, form: &str) -> Response<Body> {
    let request = request("POST", uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(form.to_owned()))
        .unwrap();
    send(pool, request).await
}

/// Posts a form that should be saved, and returns where it leads.
async fn save(pool: &SqlitePool, uri: &str, form: &str) -> String {
    let response = post(pool, uri, form).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}: {form}");
    let location = response.headers()[header::LOCATION].to_str().unwrap();
    location.to_owned()
}

#[sqlx::test]
async fn importing_uses_the_best_active_rule(pool: SqlitePool) {
    seed(&pool).await;
    add_rule(&pool, "cafe", 2).await;
    add_rule(&pool, "corner cafe", 1).await;
    // Longer still, but their categories are archived.
    add_rule(&pool, "corner cafe springfield", 3).await;
    add_rule(&pool, "acme payroll", 3).await;
    add_rule(&pool, "fake grocer", 4).await;

    let mut tx = db::begin_write(&pool).await.unwrap();
    let statement = file::parse(FILE.as_bytes()).unwrap();
    let summary = import::repo::save(&mut tx, AccountId::new(1), &statement, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(summary.imported.len(), 5);
    assert_eq!(summary.categorized, 2);
    let imported = &categories(&pool).await[4..];
    assert_eq!(imported, [None, Some(1), Some(1), None, None]);
}

#[sqlx::test]
async fn saving_a_rule_categorizes_only_what_has_no_category(pool: SqlitePool) {
    seed(&pool).await;
    let form = "pattern=corner+cafe&category=1&save=yes";
    assert_eq!(save(&pool, "/rules", form).await, "/rules");
    // The split one is left alone too.
    assert_eq!(categories(&pool).await, [Some(1), Some(2), None, None]);

    let (_, body) = get(&pool, "/rules").await;
    assert!(
        body.contains(r#"<a href="/rules/1">corner cafe</a>"#),
        "{body}"
    );
    assert!(body.contains("<td>Coffee Shops</td>"), "{body}");
}

#[sqlx::test]
async fn overwriting_changes_every_match_that_is_not_split(pool: SqlitePool) {
    seed(&pool).await;
    let form = "pattern=corner+cafe&category=1&overwrite=on&save=yes";
    save(&pool, "/rules", form).await;
    assert_eq!(categories(&pool).await, [Some(1), Some(1), None, None]);
}

#[sqlx::test]
async fn a_rule_leaves_alone_what_a_longer_one_fits(pool: SqlitePool) {
    seed(&pool).await;
    add_rule(&pool, "cafe #7", 2).await;
    add_rule(&pool, "corner cafe #12", 3).await; // Archived, so it doesn't count.

    let form = "pattern=cafe&category=1&overwrite=on&save=yes";
    save(&pool, "/rules", form).await;
    assert_eq!(categories(&pool).await, [Some(1), Some(2), None, None]);

    // The longer one still changes its own.
    let form = "pattern=cafe+%237&category=1&overwrite=on&save=yes";
    save(&pool, "/rules/1", form).await;
    assert_eq!(categories(&pool).await, [Some(1), Some(1), None, None]);
}

#[sqlx::test]
async fn a_preview_lists_the_matches_and_saves_nothing(pool: SqlitePool) {
    seed(&pool).await;
    let (status, body) = read(post(&pool, "/rules", "pattern=cafe&category=1").await).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("will categorize: 1"), "{body}");
    assert!(body.contains("Corner Cafe #12"), "{body}");
    assert!(!body.contains("CORNER CAFE #7"), "{body}");

    let form = "pattern=cafe&category=1&overwrite=on";
    let (_, body) = read(post(&pool, "/rules", form).await).await;
    assert!(body.contains("will categorize: 2"), "{body}");
    assert!(body.contains("<td>Restaurants</td>"), "{body}");

    // One that already has the chosen category doesn't change.
    let form = "pattern=cafe&category=2&overwrite=on";
    let (_, body) = read(post(&pool, "/rules", form).await).await;
    assert!(body.contains("will categorize: 1"), "{body}");

    assert_eq!(count_rules(&pool).await, 0);
    assert_eq!(categories(&pool).await, [None, Some(2), None, None]);
}

#[sqlx::test]
async fn a_rule_started_from_a_transaction_leads_back_to_it(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/transactions?month=2026-12").await;
    assert!(
        body.contains(r#"href="/rules/new?transaction=2""#),
        "{body}"
    );

    let (_, body) = get(&pool, "/rules/new?transaction=2").await;
    assert!(body.contains(r#"value="CORNER CAFE #7""#), "{body}");
    assert!(body.contains(r#"<option value="2" selected>"#), "{body}");
    assert!(body.contains(r#"name="transaction" value="2""#), "{body}");

    let form = "pattern=corner+cafe&category=2&transaction=2&save=yes";
    assert_eq!(
        save(&pool, "/rules", form).await,
        "/transactions?month=2026-12#transaction-2"
    );

    let (status, _) = get(&pool, "/rules/new?transaction=999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn bad_rules_are_refused_and_change_nothing(pool: SqlitePool) {
    seed(&pool).await;
    add_rule(&pool, "Grocer", 1).await;
    for (form, expected) in [
        ("pattern=+&category=1", "Enter some text."),
        ("pattern=cafe&category=", "Choose a category."),
        ("pattern=cafe&category=3", "That category is archived."),
        ("pattern=cafe&category=4", "That category is archived."),
        ("pattern=GROCER&category=1", "Another rule already has"),
    ] {
        let response = post(&pool, "/rules", &format!("{form}&save=yes")).await;
        let (status, body) = read(response).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
        assert!(body.contains(expected), "{form}: {body}");
    }
    assert_eq!(count_rules(&pool).await, 1);
    assert_eq!(categories(&pool).await, [None, Some(2), None, None]);
}

#[sqlx::test]
async fn a_rule_can_be_edited_and_deleted(pool: SqlitePool) {
    seed(&pool).await;
    add_rule(&pool, "cafe", 2).await;
    let (_, body) = get(&pool, "/rules/1").await;
    assert!(body.contains(r#"value="cafe""#), "{body}");

    save(&pool, "/rules/1", "pattern=grocer&category=1&save=yes").await;
    assert_eq!(categories(&pool).await, [None, Some(2), Some(1), None]);

    assert_eq!(save(&pool, "/rules/1/delete", "").await, "/rules");
    assert_eq!(count_rules(&pool).await, 0);
    assert_eq!(categories(&pool).await, [None, Some(2), Some(1), None]);

    // A page left open on the deleted rule must not change the next one.
    add_rule(&pool, "cafe", 2).await;
    let (status, _) = get(&pool, "/rules/1").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for (uri, form) in [
        ("/rules/1", "pattern=x&category=1"),
        ("/rules/1", "pattern=x&category=1&save=yes"),
        ("/rules/1/delete", ""),
    ] {
        let response = post(&pool, uri, form).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}: {form}");
    }
    assert_eq!(count_rules(&pool).await, 1);
}

#[sqlx::test]
async fn a_rule_for_an_archived_category_is_marked(pool: SqlitePool) {
    seed(&pool).await;
    add_rule(&pool, "grocer", 3).await;
    let (_, body) = get(&pool, "/rules").await;
    assert!(body.contains("Takeout (archived, so not used)"), "{body}");
}
