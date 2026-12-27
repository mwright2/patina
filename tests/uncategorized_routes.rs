mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use sqlx::SqlitePool;

/// Three cafe transactions in two spellings and two years, one of them with a
/// category, a grocer, and a split one with a part that has no category.
async fn seed(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (1, 'Checking', 'checking');
         INSERT INTO category_groups (id, name, kind) VALUES (1, 'Food', 'expense');
         INSERT INTO categories (id, group_id, name, archived) VALUES
             (1, 1, 'Groceries', 0), (2, 1, 'Coffee Shops', 0), (3, 1, 'Takeout', 1);
         INSERT INTO transactions (id, account_id, posted_on, payee, amount) VALUES
             (1, 1, '2025-12-31', 'Corner Cafe', -450),
             (2, 1, '2026-11-30', 'CORNER CAFE', -500),
             (3, 1, '2026-12-01', 'CORNER CAFE', -700),
             (4, 1, '2026-12-02', 'GROCER', -4250),
             (5, 1, '2026-12-03', 'BIG STORE', -9000);
         INSERT INTO transaction_lines (transaction_id, position, amount, category_id) VALUES
             (1, 0, -450, NULL), (2, 0, -500, NULL), (3, 0, -700, 1), (4, 0, -4250, NULL),
             (5, 0, -6000, 1), (5, 1, -3000, NULL);",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// As many payees as asked for, each with one transaction. They are named so
/// that they sort by number, and transaction 1 is `PAYEE 001`.
async fn seed_payees(pool: &SqlitePool, count: i64) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (1, 'Checking', 'checking');
         INSERT INTO category_groups (id, name, kind) VALUES (1, 'Food', 'expense');
         INSERT INTO categories (id, group_id, name) VALUES (1, 1, 'Groceries');",
    )
    .execute(pool)
    .await
    .unwrap();
    for sql in [
        "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?)
         INSERT INTO transactions (id, account_id, posted_on, payee, amount)
         SELECT i, 1, '2026-12-01', printf('PAYEE %03d', i), -100 FROM n",
        "INSERT INTO transaction_lines (transaction_id, position, amount)
         SELECT id, 0, amount FROM transactions WHERE id <= ?",
    ] {
        sqlx::query(sql).bind(count).execute(pool).await.unwrap();
    }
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

/// The category of every line, by transaction.
async fn categories(pool: &SqlitePool) -> Vec<Option<i64>> {
    sqlx::query_scalar(
        "SELECT category_id FROM transaction_lines ORDER BY transaction_id, position",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn an_empty_page_says_so(pool: SqlitePool) {
    let (status, body) = get(&pool, "/uncategorized").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Nothing is left to categorize."), "{body}");
}

#[sqlx::test]
async fn without_categories_it_points_to_setting_them_up(pool: SqlitePool) {
    seed_payees(&pool, 1).await;
    sqlx::raw_sql("DELETE FROM categories; DELETE FROM category_groups;")
        .execute(&pool)
        .await
        .unwrap();
    let (_, body) = get(&pool, "/uncategorized").await;
    assert!(body.contains("set up your categories"), "{body}");
    assert!(!body.contains("<form"), "{body}");
}

#[sqlx::test]
async fn shows_one_row_per_payee_from_every_month(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/uncategorized").await;

    assert!(
        body.contains("<strong>3</strong>, from 2 payees</p>"),
        "{body}"
    );
    // The spelling and date of the newest, and the largest group first.
    assert!(body.contains("<td>CORNER CAFE</td>"), "{body}");
    assert!(!body.contains("<td>Corner Cafe</td>"), "{body}");
    assert!(body.contains("<td>Nov 30, 2026</td>"), "{body}");
    assert!(body.contains("-$9.50"), "{body}");
    assert!(body.find("CORNER CAFE") < body.find("GROCER"), "{body}");
    // One by one is offered only where there are several.
    assert!(body.contains(r#"value="each-2""#), "{body}");
    assert!(!body.contains(r#"value="each-4""#), "{body}");
    assert!(!body.contains("Takeout"), "{body}");
}

#[sqlx::test]
async fn a_split_is_listed_but_not_changed(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/uncategorized").await;
    assert!(body.contains("Split transactions with a part"), "{body}");
    assert!(
        body.contains("-$30.00") && body.contains("-$90.00"),
        "{body}"
    );
    assert!(
        body.contains("/transactions?month=2026-12&amp;category=none"),
        "{body}"
    );

    save(&pool, "/uncategorized", "seen-5=BIG+STORE&category-5=1").await;
    assert_eq!(categories(&pool).await[4..], [Some(1), None]);
}

#[sqlx::test]
async fn saving_changes_every_chosen_payee_and_nothing_else(pool: SqlitePool) {
    seed(&pool).await;
    let form = "seen-2=CORNER+CAFE&category-2=2&seen-4=GROCER&category-4=&then=save";
    let address = save(&pool, "/uncategorized", form).await;
    assert_eq!(address, "/uncategorized?skip=0");
    // Both spellings, but not the one that had a category.
    let expected = [Some(2), Some(2), Some(1), None, Some(1), None];
    assert_eq!(categories(&pool).await, expected);

    let (_, body) = get(&pool, &address).await;
    assert!(!body.contains("CORNER CAFE"), "{body}");
    assert!(
        body.contains("<strong>1</strong>, from 1 payee</p>"),
        "{body}"
    );

    // The same page sent again, with another choice, undoes nothing.
    save(&pool, "/uncategorized", &form.replace("-2=2", "-2=1")).await;
    assert_eq!(categories(&pool).await, expected);
}

#[sqlx::test]
async fn a_payee_can_be_categorized_one_by_one(pool: SqlitePool) {
    seed(&pool).await;
    // Choices on the first page are saved on the way.
    let form = "seen-2=CORNER+CAFE&category-2=&seen-4=GROCER&category-4=1&then=each-2";
    let address = save(&pool, "/uncategorized", form).await;
    assert_eq!(address, "/uncategorized/2");
    assert_eq!(categories(&pool).await[3], Some(1));

    let (_, body) = get(&pool, &address).await;
    assert!(body.contains("Uncategorized from CORNER CAFE"), "{body}");
    assert!(body.contains("<td>Dec 31, 2025</td>"), "{body}");
    assert!(body.contains("<td>Checking</td>"), "{body}");
    assert!(body.find("Nov 30, 2026") < body.find("Dec 31, 2025"));
    assert!(!body.contains("GROCER"), "{body}");

    let form = "seen-2=2026-11-30+-500+CORNER+CAFE&category-2=2&seen-1=2025-12-31+-450+Corner+Cafe&category-1=";
    let address = save(&pool, "/uncategorized/2", form).await;
    assert_eq!(address, "/uncategorized/2?skip=0");
    assert_eq!(categories(&pool).await[..3], [None, Some(2), Some(1)]);

    // The address still works after its own transaction has a category.
    let (_, body) = get(&pool, &address).await;
    assert!(body.contains("Dec 31, 2025"), "{body}");
    assert!(!body.contains("Nov 30, 2026"), "{body}");
}

#[sqlx::test]
async fn an_id_that_now_belongs_to_another_transaction_is_left_alone(pool: SqlitePool) {
    seed(&pool).await;
    save(&pool, "/uncategorized", "seen-4=SOMEONE+ELSE&category-4=2").await;
    // The same payee and amount, but another day.
    let form = "seen-4=2026-12-01+-4250+GROCER&category-4=2";
    save(&pool, "/uncategorized/4", form).await;
    assert_eq!(categories(&pool).await[3], None);
}

#[sqlx::test]
async fn an_archived_category_saves_nothing_and_keeps_the_choices(pool: SqlitePool) {
    seed(&pool).await;
    let before = categories(&pool).await;
    let form = "seen-2=CORNER+CAFE&category-2=2&seen-4=GROCER&category-4=3";
    let (status, body) = read(post(&pool, "/uncategorized", form).await).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("Nothing was saved"), "{body}");
    assert_eq!(body.matches("aria-invalid").count(), 1, "{body}");
    assert_eq!(body.matches(r#"<option value="2" selected>"#).count(), 1);
    assert!(!body.contains("Takeout"), "{body}");
    assert_eq!(categories(&pool).await, before);
}

#[sqlx::test]
async fn long_lists_have_pages(pool: SqlitePool) {
    seed_payees(&pool, 120).await;
    let (_, body) = get(&pool, "/uncategorized").await;
    assert_eq!(body.matches("<select").count(), 50);
    assert!(body.contains("1 to 50 of 120"), "{body}");
    assert!(!body.contains("then previous page"), "{body}");

    // One of the 50 is saved, so 49 are passed over, and none is missed.
    let mut form = "then=next&category-1=1".to_owned();
    for i in 1..=50 {
        form += &format!("&seen-{i}=PAYEE+{i:03}");
    }
    let address = save(&pool, "/uncategorized", &form).await;
    assert_eq!(address, "/uncategorized?skip=49");
    let (_, body) = get(&pool, &address).await;
    assert!(!body.contains("PAYEE 050"), "{body}");
    assert!(body.contains("PAYEE 051"), "{body}");
    assert!(body.contains("50 to 99 of 119"), "{body}");

    let address = save(&pool, &address, "then=previous").await;
    assert_eq!(address, "/uncategorized?skip=0");

    // Past the end, the last page is shown.
    let (_, body) = get(&pool, "/uncategorized?skip=500").await;
    assert!(body.contains("70 to 119 of 119"), "{body}");
    assert!(!body.contains("then next page"), "{body}");
}

#[sqlx::test]
async fn a_rule_started_here_leads_back_here(pool: SqlitePool) {
    seed(&pool).await;
    let form = "seen-2=CORNER+CAFE&category-2=2&then=rule-2";
    let address = save(&pool, "/uncategorized?skip=1", form).await;
    assert_eq!(address, "/rules/new?transaction=2&uncategorized=1");

    // The choice was saved first, so the rule starts with it.
    let (_, body) = get(&pool, &address).await;
    assert!(body.contains(r#"<option value="2" selected>"#), "{body}");
    assert!(body.contains(r#"name="uncategorized" value="1""#), "{body}");
    assert!(
        body.contains(r#"<a href="/uncategorized?skip=1">Cancel"#),
        "{body}"
    );

    let form = "pattern=cafe&category=2&transaction=2&uncategorized=1&save=yes";
    assert_eq!(save(&pool, "/rules", form).await, "/uncategorized?skip=1");
}

#[sqlx::test]
async fn bad_requests_are_not_found(pool: SqlitePool) {
    seed(&pool).await;
    let (status, _) = get(&pool, "/uncategorized/999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for form in [
        "seen-4=GROCER&category-4=999",
        "seen-4=GROCER&category-4=food",
        "category-4=1",
        "then=rule-x",
    ] {
        let response = post(&pool, "/uncategorized", form).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{form}");
    }
    assert_eq!(categories(&pool).await[3], None);
}
