mod common;

use axum::{
    body::Body,
    http::{Response, StatusCode, header},
};
use chrono::{Days, Local};
use common::{get, read, request, send};
use sqlx::SqlitePool;

const CSV: &str = include_str!("fixtures/BANK_NAME.csv");

/// Two accounts and an archived one.
async fn seed(pool: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO accounts (id, name, kind, archived) VALUES
             (1, 'Checking', 'checking', 0), (2, 'Visa', 'credit_card', 0),
             (3, 'Old Savings', 'savings', 1);",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// A bank file with transactions as (ID, date, amount), and its balance as
/// (moment, amount).
fn qfx(transactions: &[(&str, &str, &str)], balance: (&str, &str)) -> String {
    let mut file = "<OFX><CURDEF>USD<ACCTID>000\n".to_owned();
    for (id, date, amount) in transactions {
        file += &format!(
            "<STMTTRN><DTPOSTED>{date}<TRNAMT>{amount}<FITID>{id}<NAME>PAYEE {id}</STMTTRN>\n"
        );
    }
    let (as_of, amount) = balance;
    file + &format!("<LEDGERBAL><BALAMT>{amount}<DTASOF>{as_of}</LEDGERBAL></OFX>\n")
}

/// Imports a file the way a browser does, and returns the page as text.
async fn import(pool: &SqlitePool, account: i64, file: &str) -> String {
    let body = format!(
        "--XX\r\nContent-Disposition: form-data; name=\"file\"; filename=\"export\"\r\n\r\n\
         {file}\r\n--XX--\r\n"
    );
    let request = request("POST", &format!("/accounts/{account}/import"))
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=XX")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(body))
        .unwrap();
    let (status, body) = read(send(pool, request).await).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    text(&body)
}

async fn post(pool: &SqlitePool, uri: &str, form: &str) -> Response<Body> {
    let request = request("POST", uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(form.to_owned()))
        .unwrap();
    send(pool, request).await
}

/// Types a balance that should be saved.
async fn type_balance(pool: &SqlitePool, account: i64, date: &str, amount: &str) {
    let uri = format!("/accounts/{account}/balances");
    let response = post(pool, &uri, &format!("date={date}&amount={amount}")).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER, "{date} {amount}");
    assert_eq!(response.headers()[header::LOCATION], uri);
}

/// The words on a page, without its tags.
fn text(html: &str) -> String {
    let parts = html.split('<').filter_map(|part| part.split_once('>'));
    let words = parts.flat_map(|(_, text)| text.split_whitespace());
    words.collect::<Vec<_>>().join(" ")
}

async fn page(pool: &SqlitePool, uri: &str) -> String {
    let (status, body) = get(pool, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}");
    text(&body)
}

#[track_caller]
fn assert_has(text: &str, expected: &str) {
    assert!(text.contains(expected), "no {expected:?} in: {text}");
}

#[sqlx::test]
async fn an_account_without_a_balance_says_so(pool: SqlitePool) {
    seed(&pool).await;
    let accounts = page(&pool, "/accounts").await;
    assert_has(&accounts, "Checking Checking Import No balance yet Add");
    assert!(!accounts.contains("Total"), "{accounts}");
    let balances = page(&pool, "/accounts/1/balances").await;
    assert_has(&balances, "No balance yet.");
}

#[sqlx::test]
async fn older_transactions_imported_later_do_not_change_the_balance(pool: SqlitePool) {
    seed(&pool).await;
    let recent = [("5", "20261201", "-100.00"), ("6", "20261219", "1500.00")];
    let result = import(&pool, 1, &qfx(&recent, ("20261220090000", "2000.00"))).await;
    assert_has(&result, "Balance saved: $2,000.00 on Dec 20, 2026");
    assert_has(&result, "Balance now : $2,000.00 .");

    // The bank writes today's balance in a file for older months too.
    let older = [("1", "20260105", "-300.00"), ("2", "20260331", "-45.67")];
    let result = import(&pool, 1, &qfx(&older, ("20261220093000", "2000.00"))).await;
    assert_has(&result, "New transactions: 2");
    let accounts = page(&pool, "/accounts").await;
    assert_has(&accounts, "$2,000.00");
    assert!(!accounts.contains("expected"), "{accounts}");
    let balances = page(&pool, "/accounts/1/balances").await;
    assert_has(&balances, "Dec 20, 2026 09:30 Bank file As expected");
}

#[sqlx::test]
async fn transactions_after_the_balance_are_added_to_it(pool: SqlitePool) {
    seed(&pool).await;
    let transactions = [
        ("1", "20261220", "-10.00"),
        ("2", "20261221", "-100.00"),
        ("3", "20261222", "-50.00"),
    ];
    import(&pool, 1, &qfx(&transactions, ("20261223", "9999.00"))).await;
    sqlx::raw_sql("DELETE FROM account_balances")
        .execute(&pool)
        .await
        .unwrap();

    type_balance(&pool, 1, "2026-12-20", "%242,000").await;
    let balances = page(&pool, "/accounts/1/balances").await;
    assert_has(
        &balances,
        "Balance of Checking $1,850.00 Typed for Dec 20, 2026",
    );
    assert_has(&balances, "and 2 later transactions");
}

#[sqlx::test]
async fn a_difference_is_shown_and_the_banks_balance_is_used(pool: SqlitePool) {
    seed(&pool).await;
    import(&pool, 1, &qfx(&[], ("20261130120000", "2000.00"))).await;
    let december = [("1", "20261210", "-500.00")];
    let result = import(&pool, 1, &qfx(&december, ("20261220120000", "1450.00"))).await;

    let difference = "$50.00 less than expected between Nov 30, 2026 and Dec 20, 2026";
    assert_has(&result, difference);
    let accounts = page(&pool, "/accounts").await;
    assert_has(&accounts, difference);
    assert_has(&accounts, "$1,450.00");

    // It is still there after a balance that is as expected.
    import(&pool, 1, &qfx(&[], ("20261221120000", "1450.00"))).await;
    assert_has(&page(&pool, "/accounts").await, difference);

    // The missing transaction explains it.
    let missing = [december[0], ("2", "20261212", "-50.00")];
    import(&pool, 1, &qfx(&missing, ("20261222120000", "1450.00"))).await;
    let balances = page(&pool, "/accounts/1/balances").await;
    assert!(!balances.contains("less than"), "{balances}");
}

#[sqlx::test]
async fn importing_a_file_again_can_add_only_its_balance(pool: SqlitePool) {
    seed(&pool).await;
    let file = qfx(&[("1", "20261210", "-500.00")], ("20261220", "2000.00"));
    import(&pool, 1, &file).await;
    // As if it had been imported before balances were saved.
    sqlx::raw_sql("DELETE FROM account_balances")
        .execute(&pool)
        .await
        .unwrap();

    let result = import(&pool, 1, &file).await;
    assert_has(&result, "New transactions: 0");
    assert_has(&result, "Balance saved: $2,000.00 on Dec 20, 2026");
    let result = import(&pool, 1, &file).await;
    assert_has(&result, "Balance saved before: $2,000.00");
    assert!(!result.contains("Undo this import"), "{result}");

    // It is an import of its own. Undoing it leaves the transactions alone.
    let imports = page(&pool, "/imports").await;
    assert_has(&imports, "export Checking Only a balance Undo");
    let undo = page(&pool, "/imports/2/undo").await;
    assert_has(&undo, "will be deleted: 0");
    assert_has(
        &undo,
        "balance of $2,000.00 on Dec 20, 2026 will be deleted",
    );
    let response = post(&pool, "/imports/2/undo", "").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_has(&page(&pool, "/accounts").await, "No balance yet");
    assert_has(&page(&pool, "/transactions").await, "PAYEE 1");
}

#[sqlx::test]
async fn undoing_an_import_goes_back_to_the_balance_before_it(pool: SqlitePool) {
    seed(&pool).await;
    import(
        &pool,
        1,
        &qfx(&[("1", "20261110", "-5.00")], ("20261130", "2000.00")),
    )
    .await;
    import(
        &pool,
        1,
        &qfx(&[("2", "20261210", "-500.00")], ("20261220", "1500.00")),
    )
    .await;
    assert_has(&page(&pool, "/accounts").await, "$1,500.00");

    post(&pool, "/imports/2/undo", "").await;
    let accounts = page(&pool, "/accounts").await;
    assert_has(&accounts, "Bank's balance on Nov 30, 2026");
    assert_has(&accounts, "$2,000.00");
}

#[sqlx::test]
async fn a_csv_has_no_balance_so_one_can_be_typed(pool: SqlitePool) {
    seed(&pool).await;
    let result = import(&pool, 1, CSV).await;
    assert_has(&result, "No balance was found in this file.");

    // The file's last transaction, of -100, is after this day.
    type_balance(&pool, 1, "2026-12-01", "600").await;
    assert_has(&page(&pool, "/accounts").await, "$500.00");
    // Typing the same day again corrects it.
    type_balance(&pool, 1, "2026-12-01", "700").await;
    let balances = page(&pool, "/accounts/1/balances").await;
    assert_has(&balances, "$600.00 Typed for Dec 1, 2026");
    assert_eq!(balances.matches("Remove").count(), 1, "{balances}");
}

#[sqlx::test]
async fn the_total_counts_what_is_owed_and_names_what_is_missing(pool: SqlitePool) {
    seed(&pool).await;
    type_balance(&pool, 1, "2026-12-01", "2000").await;
    assert_has(
        &page(&pool, "/accounts").await,
        "Total without Visa $2,000.00",
    );
    type_balance(&pool, 2, "2026-12-01", "-450").await;
    assert_has(&page(&pool, "/accounts").await, "Total $1,550.00");
}

#[sqlx::test]
async fn an_archived_account_keeps_its_balances_but_gets_no_new_one(pool: SqlitePool) {
    seed(&pool).await;
    type_balance(&pool, 1, "2026-12-01", "2000").await;
    type_balance(&pool, 2, "2026-12-01", "-450").await;
    sqlx::raw_sql("UPDATE accounts SET archived = 1 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();

    assert_has(&page(&pool, "/accounts").await, "Total -$450.00");
    let balances = page(&pool, "/accounts/1/balances").await;
    assert_has(&balances, "Balance of Checking (archived) $2,000.00");
    assert!(!balances.contains("Type a balance"), "{balances}");

    let response = post(&pool, "/accounts/1/balances", "date=2026-12-02&amount=1").await;
    let (status, body) = read(response).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_has(&text(&body), "Balance of Checking (archived) $2,000.00");
}

#[sqlx::test]
async fn only_a_typed_balance_can_be_removed(pool: SqlitePool) {
    seed(&pool).await;
    import(&pool, 1, &qfx(&[], ("20261130", "2000.00"))).await;
    type_balance(&pool, 1, "2026-12-01", "9").await;

    for uri in [
        "/accounts/1/balances/1/delete",
        "/accounts/2/balances/2/delete",
        "/accounts/1/balances/999/delete",
    ] {
        let response = post(&pool, uri, "").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    let response = post(&pool, "/accounts/1/balances/2/delete", "").await;
    assert_eq!(response.headers()[header::LOCATION], "/accounts/1/balances");
    let balances = page(&pool, "/accounts/1/balances").await;
    assert_has(&balances, "Balance of Checking $2,000.00 Bank's balance");
}

#[sqlx::test]
async fn bad_fields_are_reported_and_kept(pool: SqlitePool) {
    seed(&pool).await;
    let today = Local::now().date_naive();
    let tomorrow = today + Days::new(1);
    for (form, expected) in [
        ("date=soon&amount=1".to_owned(), "Enter a date"),
        ("date=0026-12-01&amount=1".to_owned(), "Enter a date"),
        (format!("date={tomorrow}&amount=1"), "come yet."),
        ("date=2026-12-01&amount=".to_owned(), "Enter an amount"),
        (
            "date=2026-12-01&amount=1000000000.01".to_owned(),
            "too large",
        ),
    ] {
        let (status, body) = read(post(&pool, "/accounts/1/balances", &form).await).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
        assert!(body.contains(expected), "{form}: {body}");
        let date = form.split(['=', '&']).nth(1).unwrap();
        assert!(body.contains(&format!(r#"value="{date}""#)), "{form}");
    }
    assert_has(&page(&pool, "/accounts").await, "No balance yet");

    type_balance(&pool, 1, &today.to_string(), "75").await;
    let balances = page(&pool, "/accounts/1/balances").await;
    assert_has(&balances, ", today Pending");

    let (status, _) = get(&pool, "/accounts/999/balances").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
