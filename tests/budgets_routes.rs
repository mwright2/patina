mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use common::{get, read, request, send};
use sqlx::SqlitePool;

/// Categories of every kind, two of them archived, and two months of
/// transactions. December has one without a category.
async fn seed(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind) VALUES (1, 'Checking', 'checking');
         INSERT INTO category_groups (id, name, kind, archived) VALUES
             (1, 'Food', 'expense', 0), (2, 'Income', 'income', 0),
             (3, 'Transfers', 'transfer', 0), (4, 'Old Group', 'expense', 1);
         INSERT INTO categories (id, group_id, name, archived) VALUES
             (1, 1, 'Groceries', 0), (2, 1, 'Restaurants', 0), (3, 2, 'Paychecks', 0),
             (4, 3, 'Card Payment', 0), (5, 1, 'Takeout', 1), (6, 4, 'Old Things', 0);
         INSERT INTO transactions (id, account_id, posted_on, payee, amount) VALUES
             (1, 1, '2026-11-30', 'TAKEOUT PLACE', -1500),
             (2, 1, '2026-12-01', 'GROCER', -45000),
             (3, 1, '2026-12-02', 'BISTRO', -2500),
             (4, 1, '2026-12-03', 'PAYROLL', 200000),
             (5, 1, '2026-12-04', 'CARD', -77700),
             (6, 1, '2026-12-05', 'MYSTERY', -1234);
         INSERT INTO transaction_lines (transaction_id, position, amount, category_id) VALUES
             (1, 0, -1500, 5), (2, 0, -45000, 1), (3, 0, -2500, 2),
             (4, 0, 200000, 3), (5, 0, -77700, 4), (6, 0, -1234, NULL);",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn post(pool: &SqlitePool, uri: &str, form: &str) -> Response<Body> {
    let request = request("POST", uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(form.to_owned()))
        .unwrap();
    send(pool, request).await
}

/// Posts a form that should be saved. Every one leads back to its month.
async fn save(pool: &SqlitePool, uri: &str, form: &str) {
    let response = post(pool, uri, form).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}: {form}");
    let month = uri.split_once("month=").unwrap().1;
    assert_eq!(
        response.headers()[header::LOCATION],
        format!("/budget?month={month}")
    );
}

/// Posts a form that should be refused, and returns the page.
async fn refused(pool: &SqlitePool, uri: &str, form: &str) -> String {
    let (status, body) = read(post(pool, uri, form).await).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {form}");
    body
}

/// The text of the table row that starts with a name, without its tags.
async fn row(pool: &SqlitePool, month: &str, name: &str) -> String {
    let (status, body) = get(pool, &format!("/budget?month={month}")).await;
    assert_eq!(status, StatusCode::OK);
    body.split("<tr")
        .filter_map(|row| row.split_once('>'))
        .map(|(_, row)| row.split("</tr>").next().unwrap())
        .map(|row| {
            let text = row.split('<').filter_map(|part| part.split_once('>'));
            let words = text.flat_map(|(_, text)| text.split_whitespace());
            words.collect::<Vec<_>>().join(" ")
        })
        .find(|text| text.starts_with(name))
        .unwrap_or_default()
}

#[sqlx::test]
async fn without_categories_it_points_to_setting_them_up(pool: SqlitePool) {
    let (status, body) = get(&pool, "/budget").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("set up your categories"), "{body}");
}

#[sqlx::test]
async fn shows_what_was_spent_before_there_is_a_budget(pool: SqlitePool) {
    seed(&pool).await;
    assert_eq!(
        row(&pool, "2026-12", "Groceries").await,
        "Groceries None Off $450.00"
    );
    let (_, body) = get(&pool, "/budget?month=2026-12").await;
    assert!(!body.contains("over</strong>"), "{body}");
    // Transfers are never here, and archived ones only when they matter.
    for name in ["Card Payment", "777.00", "Takeout", "Old Things"] {
        assert!(!body.contains(name), "{name}: {body}");
    }
    assert_eq!(
        row(&pool, "2026-11", "Takeout").await,
        "Takeout (archived) None Off $15.00"
    );
}

#[sqlx::test]
async fn saves_only_the_amounts_that_were_changed(pool: SqlitePool) {
    seed(&pool).await;
    let uri = "/budget/edit?month=2026-12";
    save(
        &pool,
        uri,
        "applies=onward&amount-1=%24400&was-1=&amount-2=0&was-2=&amount-3=2,500&was-3=",
    )
    .await;

    assert_eq!(
        row(&pool, "2026-12", "Groceries").await,
        "Groceries $400.00 Off $450.00 $50.00 over"
    );
    // Zero is a budget, so any spending is over it.
    assert_eq!(
        row(&pool, "2026-12", "Restaurants").await,
        "Restaurants $0.00 Off $25.00 $25.00 over"
    );
    assert_eq!(
        row(&pool, "2026-12", "Paychecks").await,
        "Paychecks $2,500.00 $2,000.00 $500.00"
    );
    assert_eq!(
        row(&pool, "2026-12", "Total").await,
        "Total $400.00 $475.00 $75.00 over"
    );
    let (_, body) = get(&pool, "/budget?month=2026-12").await;
    assert!(body.contains("<strong>$2,100.00</strong>"), "{body}");
    // It holds for later months, across the year.
    assert_eq!(
        row(&pool, "2027-01", "Groceries").await,
        "Groceries $400.00 Off $0.00 $400.00"
    );

    // From a page opened before those were saved: only Restaurants was typed.
    save(
        &pool,
        uri,
        "applies=one-month&amount-1=&was-1=&amount-2=30&was-2=",
    )
    .await;
    assert_eq!(
        row(&pool, "2026-12", "Groceries").await,
        "Groceries $400.00 Off $450.00 $50.00 over"
    );
    assert_eq!(
        row(&pool, "2026-12", "Restaurants").await,
        "Restaurants $30.00 this month only Off $25.00 $5.00"
    );
    assert_eq!(
        row(&pool, "2027-01", "Restaurants").await,
        "Restaurants $0.00 Off $0.00 $0.00"
    );

    // Clearing an amount leaves no budget.
    save(
        &pool,
        "/budget/edit?month=2027-01",
        "amount-1=&was-1=%24400.00",
    )
    .await;
    assert_eq!(
        row(&pool, "2027-01", "Groceries").await,
        "Groceries None Off $0.00"
    );
}

#[sqlx::test]
async fn one_bad_amount_saves_nothing_and_keeps_what_was_typed(pool: SqlitePool) {
    seed(&pool).await;
    let form = "applies=one-month&amount-1=400&was-1=&amount-2=lots&was-2=&amount-3=-1&was-3=";
    let body = refused(&pool, "/budget/edit?month=2026-12", form).await;

    assert!(body.contains("Nothing was saved."), "{body}");
    assert!(body.contains(r#"id="error-2""#), "{body}");
    assert!(body.contains("A budget can&#39;t be negative."), "{body}");
    assert!(!body.contains(r#"id="error-1""#), "{body}");
    assert!(body.contains(r#"name="amount-1" value="400""#), "{body}");
    assert!(body.contains(r#"name="was-1" value="""#), "{body}");
    assert!(body.contains(r#"value="one-month" checked"#), "{body}");
    assert_eq!(
        row(&pool, "2026-12", "Groceries").await,
        "Groceries None Off $450.00"
    );
}

#[sqlx::test]
async fn the_edit_page_starts_on_the_chosen_amount(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/budget/edit?month=2027-01&category=2").await;
    assert_eq!(body.matches(" autofocus").count(), 1, "{body}");
    assert!(
        body.contains(r#"name="amount-2" value="" autocomplete="off" autofocus"#),
        "{body}"
    );
    // What was spent the month before.
    assert!(body.contains("$450.00"), "{body}");
    assert!(!body.contains("Card Payment"), "{body}");
}

#[sqlx::test]
async fn carrying_over_starts_moves_and_stops(pool: SqlitePool) {
    seed(&pool).await;
    save(&pool, "/budget/edit?month=2026-12", "amount-1=400&was-1=").await;
    let (_, body) = get(&pool, "/budget/carry-over/1?month=2026-12").await;
    assert!(body.contains(r#"value="2026-12""#), "{body}");
    assert!(!body.contains("Stop carrying over"), "{body}");

    let uri = "/budget/carry-over/1?month=2026-12";
    save(&pool, uri, "from=2026-12&amount=20&replaces=&action=start").await;
    assert_eq!(
        row(&pool, "2026-12", "Groceries").await,
        "Groceries $400.00 $20.00 $450.00 $30.00 over"
    );
    assert_eq!(
        row(&pool, "2027-01", "Groceries").await,
        "Groceries $400.00 -$30.00 $0.00 $370.00"
    );

    let uri = "/budget/carry-over/1?month=2027-01";
    let (_, body) = get(&pool, uri).await;
    assert!(
        body.contains(r#"name="replaces" value="2026-12""#),
        "{body}"
    );
    save(&pool, uri, "from=2027-02&action=stop").await;
    assert_eq!(
        row(&pool, "2027-02", "Groceries").await,
        "Groceries $400.00 Off $0.00 $400.00"
    );
    assert_eq!(
        row(&pool, "2027-01", "Groceries").await,
        "Groceries $400.00 -$30.00 $0.00 $370.00"
    );

    save(
        &pool,
        uri,
        "from=2027-01&amount=-%245&replaces=2026-12&action=start",
    )
    .await;
    assert_eq!(
        row(&pool, "2026-12", "Groceries").await,
        "Groceries $400.00 Off $450.00 $50.00 over"
    );
    assert_eq!(
        row(&pool, "2027-01", "Groceries").await,
        "Groceries $400.00 -$5.00 $0.00 $395.00"
    );
}

#[sqlx::test]
async fn bad_carry_over_fields_are_reported(pool: SqlitePool) {
    seed(&pool).await;
    let uri = "/budget/carry-over/1?month=2026-12";
    let body = refused(&pool, uri, "from=soon&amount=lots&action=start").await;
    assert!(body.contains(r#"id="from-error""#), "{body}");
    assert!(body.contains(r#"id="amount-error""#), "{body}");
    assert!(body.contains(r#"value="lots""#), "{body}");

    save(&pool, uri, "from=2026-12&amount=&action=start").await;
    let body = refused(&pool, uri, "from=soon&action=stop").await;
    assert!(body.contains(r#"id="stop-error""#), "{body}");
    assert!(!body.contains(r#"id="from-error""#), "{body}");
}

#[sqlx::test]
async fn an_archived_category_keeps_its_budget_until_it_is_cleared(pool: SqlitePool) {
    seed(&pool).await;
    save(&pool, "/budget/edit?month=2026-12", "amount-1=400&was-1=").await;
    sqlx::raw_sql("UPDATE categories SET archived = 1 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();

    let (_, body) = get(&pool, "/budget?month=2027-02").await;
    assert!(body.contains("Groceries (archived)"), "{body}");
    assert!(body.contains("until you clear the amount"), "{body}");

    save(&pool, "/budget/edit?month=2027-01", "amount-1=&was-1=400").await;
    let (_, body) = get(&pool, "/budget?month=2027-02").await;
    assert!(!body.contains("Groceries"), "{body}");
    assert_eq!(
        row(&pool, "2026-12", "Groceries").await,
        "Groceries (archived) $400.00 Off $450.00 $50.00 over"
    );
}

#[sqlx::test]
async fn links_to_the_transactions_behind_a_number(pool: SqlitePool) {
    seed(&pool).await;
    let (_, body) = get(&pool, "/budget?month=2026-12").await;
    assert!(body.contains("aren't complete"), "{body}");
    assert!(body.contains("category: 1, with $12.34 out"), "{body}");
    for link in ["category=1\"", "category=none\""] {
        let link = format!("/transactions?month=2026-12&amp;{link}");
        assert!(body.contains(&link), "{link}: {body}");
    }

    assert!(body.contains(r#"<a href="/uncategorized">those"#), "{body}");

    let (_, body) = get(&pool, "/budget?month=2026-11").await;
    assert!(!body.contains("aren't complete"), "{body}");
}

#[sqlx::test]
async fn other_months_and_categories_are_not_found(pool: SqlitePool) {
    seed(&pool).await;
    for uri in [
        "/budget?month=december",
        "/budget/edit?month=2026-13",
        "/budget/carry-over/999?month=2026-12",
        // Income and transfers don't carry over.
        "/budget/carry-over/3?month=2026-12",
        "/budget/carry-over/4?month=2026-12",
    ] {
        let (status, _) = get(&pool, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let uri = "/budget/carry-over/3?month=2026-12";
    let response = post(&pool, uri, "from=2026-12&amount=1&action=start").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // A transfer can't be given a budget either.
    save(&pool, "/budget/edit?month=2026-12", "amount-4=5&was-4=").await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM budget_amounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}
