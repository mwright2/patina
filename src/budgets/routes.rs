use std::collections::HashMap;

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use chrono::Local;
use serde::Deserialize;

use super::{
    model::{self, AmountError, Applies, Changes, Figures, History},
    repo::{self, Uncategorized},
};
use crate::{
    categories::{self, Category, GroupKind, GroupWithCategories},
    db,
    kernel::{CategoryId, Money, YearMonth},
    web::{AppState, Error, render},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/budget", get(show))
        .route("/budget/edit", get(edit).post(save))
        .route(
            "/budget/carry-over/{id}",
            get(carry_over).post(save_carry_over),
        )
}

#[derive(Debug, Deserialize)]
struct MonthQuery {
    month: Option<String>,
    /// The category whose amount to start on, when editing.
    category: Option<i64>,
}

impl MonthQuery {
    /// The month in the address, or else the current one.
    fn month(&self) -> Result<YearMonth, Error> {
        match &self.month {
            Some(text) => text.parse().map_err(|_| Error::NotFound),
            None => Ok(YearMonth::of(Local::now().date_naive())),
        }
    }
}

/// A category as the pages show it.
struct Row {
    category: Category,
    is_archived: bool,
    figures: Figures,
    this_month_only: bool,
    last_month: Money,
}

struct Group {
    name: String,
    rows: Vec<Row>,
}

impl Group {
    fn total(&self) -> Figures {
        self.rows.iter().map(|row| row.figures).sum()
    }
}

/// The groups of one kind. Those with nothing to show are left out.
struct Section {
    groups: Vec<Group>,
}

impl Section {
    fn new(
        kind: GroupKind,
        all: &[GroupWithCategories],
        histories: &HashMap<CategoryId, History>,
        month: YearMonth,
    ) -> Self {
        let nothing = History::default();
        let row = |entry: &GroupWithCategories, category: &Category| {
            let history = histories.get(&category.id).unwrap_or(&nothing);
            Row {
                category: category.clone(),
                is_archived: entry.is_archived(category),
                figures: history.figures(month),
                this_month_only: history.one_month_amounts.contains_key(&month),
                last_month: history.actual(month.prev()),
            }
        };
        let groups = all
            .iter()
            .filter(|entry| entry.group.kind == kind)
            .map(|entry| Group {
                name: entry.group.name.to_string(),
                rows: entry
                    .categories
                    .iter()
                    .map(|category| row(entry, category))
                    .filter(|row| !row.is_archived || row.figures.has_something())
                    .collect(),
            })
            .filter(|group| !group.rows.is_empty())
            .collect();
        Section { groups }
    }

    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.groups.iter().flat_map(|group| &group.rows)
    }

    fn total(&self) -> Figures {
        self.rows().map(|row| row.figures).sum()
    }

    /// What was spent in categories without a budget.
    fn unplanned(&self) -> Money {
        self.rows()
            .filter(|row| row.figures.left().is_none())
            .map(|row| row.figures.actual)
            .sum()
    }

    /// Archived categories that still have a budget.
    fn has_archived_budget(&self) -> bool {
        self.rows()
            .any(|row| row.is_archived && row.figures.budget.is_some())
    }
}

#[derive(Template)]
#[template(path = "budgets/month.html")]
struct MonthPage {
    month: YearMonth,
    income: Section,
    expenses: Section,
    uncategorized: Uncategorized,
}

impl MonthPage {
    /// Expected income that no budget uses. Negative if budgets use more.
    fn unassigned(&self) -> Option<Money> {
        let income = self.income.total().budget?;
        Some(income - self.expenses.total().budget.unwrap_or(Money::ZERO))
    }
}

async fn show(
    State(state): State<AppState>,
    Query(query): Query<MonthQuery>,
) -> Result<Html<String>, Error> {
    let month = query.month()?;
    // One transaction, so that every query sees the same data (0008).
    let mut tx = state.pool.begin().await?;
    let histories = repo::load(&mut tx, month).await?;
    let uncategorized = repo::uncategorized(&mut tx, month).await?;
    let groups = categories::repo::list_all(&mut tx).await?;

    render(&MonthPage {
        month,
        income: Section::new(GroupKind::Income, &groups, &histories, month),
        expenses: Section::new(GroupKind::Expense, &groups, &histories, month),
        uncategorized,
    })
}

/// What was sent for each category: `amount-ID` as it was typed, and `was-ID`
/// as the page first showed it.
type AmountsForm = HashMap<String, String>;

#[derive(Template)]
#[template(path = "budgets/edit.html")]
struct EditPage {
    month: YearMonth,
    income: Section,
    expenses: Section,
    /// Empty when the page is first opened.
    form: AmountsForm,
    errors: HashMap<CategoryId, AmountError>,
    /// The category to start on.
    focus: Option<CategoryId>,
}

impl EditPage {
    /// What a field holds: what was sent, or else the budget.
    fn value(&self, field: &str, row: &Row) -> String {
        match self.form.get(&format!("{field}-{}", row.category.id)) {
            Some(text) => text.clone(),
            None => row
                .figures
                .budget
                .map_or_else(String::new, |budget| budget.to_string()),
        }
    }

    fn error(&self, row: &Row) -> Option<&AmountError> {
        self.errors.get(&row.category.id)
    }

    fn one_month(&self) -> bool {
        applies(&self.form) == Applies::OneMonth
    }
}

fn applies(form: &AmountsForm) -> Applies {
    match form.get("applies").map(String::as_str) {
        Some("one-month") => Applies::OneMonth,
        _ => Applies::Onward,
    }
}

async fn edit(
    State(state): State<AppState>,
    Query(query): Query<MonthQuery>,
) -> Result<Html<String>, Error> {
    let focus = query.category.map(CategoryId::new);
    edit_page(
        &state,
        query.month()?,
        AmountsForm::new(),
        HashMap::new(),
        focus,
    )
    .await
}

async fn edit_page(
    state: &AppState,
    month: YearMonth,
    form: AmountsForm,
    errors: HashMap<CategoryId, AmountError>,
    focus: Option<CategoryId>,
) -> Result<Html<String>, Error> {
    let mut tx = state.pool.begin().await?;
    let histories = repo::load(&mut tx, month).await?;
    let groups = categories::repo::list_all(&mut tx).await?;

    render(&EditPage {
        month,
        income: Section::new(GroupKind::Income, &groups, &histories, month),
        expenses: Section::new(GroupKind::Expense, &groups, &histories, month),
        form,
        errors,
        focus,
    })
}

/// Saves every amount that was changed, or none of them if one is wrong.
async fn save(
    State(state): State<AppState>,
    Query(query): Query<MonthQuery>,
    Form(form): Form<AmountsForm>,
) -> Result<Response, Error> {
    let month = query.month()?;
    let mut tx = db::begin_write(&state.pool).await?;
    let groups = categories::repo::list_all(&mut tx).await?;

    let mut errors = HashMap::new();
    for entry in &groups {
        if entry.group.kind == GroupKind::Transfer {
            continue;
        }
        for category in &entry.categories {
            let id = category.id;
            let Some(text) = form.get(&format!("amount-{id}")) else {
                continue;
            };
            let was = form.get(&format!("was-{id}")).map(String::as_str);
            match model::parse_budget(text) {
                // Compared with what the page showed, not with what is stored,
                // so that an old page changes only what was typed in it.
                Ok(amount) if Ok(amount) == model::parse_budget(was.unwrap_or_default()) => {}
                Ok(amount) => repo::set_amount(&mut tx, id, month, amount, applies(&form)).await?,
                Err(error) => {
                    errors.insert(id, error);
                }
            }
        }
    }

    if errors.is_empty() {
        tx.commit().await?;
        return Ok(Redirect::to(&format!("/budget?month={month}")).into_response());
    }
    drop(tx); // Rolls back, and frees the write lock before the page is built.

    let page = edit_page(&state, month, form, errors, None).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CarryOverForm {
    from: String,
    amount: String,
    /// The start that this one replaces, if the category carries over.
    replaces: String,
    /// Which button was pressed: `start` or `stop`.
    action: String,
}

#[derive(Debug, Default)]
struct CarryOverErrors {
    from: Option<&'static str>,
    stop_from: Option<&'static str>,
    amount: Option<AmountError>,
}

const ENTER_MONTH: &str = "Enter a month as YYYY-MM, such as 2027-01.";

#[derive(Template)]
#[template(path = "budgets/carry_over.html")]
struct CarryOverPage {
    category: Category,
    month: YearMonth,
    changes: Changes,
    /// When it started and with how much, if it is on in this month.
    start: Option<(YearMonth, Money)>,
    form: CarryOverForm,
    stop_from: String,
    errors: CarryOverErrors,
}

async fn carry_over(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<MonthQuery>,
) -> Result<Html<String>, Error> {
    let month = query.month()?;
    carry_over_page(&state, id, month, None, CarryOverErrors::default()).await
}

/// `sent` is `None` when the page is first opened.
async fn carry_over_page(
    state: &AppState,
    id: i64,
    month: YearMonth,
    sent: Option<CarryOverForm>,
    errors: CarryOverErrors,
) -> Result<Html<String>, Error> {
    let mut tx = state.pool.begin().await?;
    let category = expense_category(&mut tx, id).await?;
    let changes = repo::list_carry_overs(&mut tx, category.id).await?;
    let start = model::in_force(&changes, month);

    let (from, amount) = start.unwrap_or((month, Money::ZERO));
    let mut form = CarryOverForm {
        from: from.to_string(),
        amount: amount.to_string(),
        replaces: start.map_or_else(String::new, |(from, _)| from.to_string()),
        action: String::new(),
    };
    let mut stop_from = month.to_string();
    match sent {
        Some(sent) if sent.action == "stop" => stop_from = sent.from,
        Some(sent) => form = sent,
        None => {}
    }

    render(&CarryOverPage {
        category,
        month,
        changes,
        start,
        form,
        stop_from,
        errors,
    })
}

async fn save_carry_over(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<MonthQuery>,
    Form(form): Form<CarryOverForm>,
) -> Result<Response, Error> {
    let month = query.month()?;
    let from = form.from.trim().parse::<YearMonth>();
    let mut tx = db::begin_write(&state.pool).await?;
    let category_id = expense_category(&mut tx, id).await?.id;

    let errors = if form.action == "stop" {
        match from {
            Ok(from) => {
                repo::stop_carry_over(&mut tx, category_id, from).await?;
                None
            }
            Err(_) => Some(CarryOverErrors {
                stop_from: Some(ENTER_MONTH),
                ..Default::default()
            }),
        }
    } else {
        match (from, model::parse_starting_amount(&form.amount)) {
            (Ok(from), Ok(amount)) => {
                let replaces = form.replaces.parse().ok();
                repo::start_carry_over(&mut tx, category_id, from, amount, replaces).await?;
                None
            }
            (from, amount) => Some(CarryOverErrors {
                from: from.is_err().then_some(ENTER_MONTH),
                amount: amount.err(),
                ..Default::default()
            }),
        }
    };

    let Some(errors) = errors else {
        tx.commit().await?;
        return Ok(Redirect::to(&format!("/budget?month={month}")).into_response());
    };
    drop(tx); // Rolls back, and frees the write lock before the page is built.

    let page = carry_over_page(&state, id, month, Some(form), errors).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

/// Only expense categories can carry over.
async fn expense_category(
    conn: &mut sqlx::SqliteConnection,
    id: i64,
) -> Result<Category, db::Error> {
    let category = categories::repo::get(conn, CategoryId::new(id)).await?;
    let group = categories::repo::get_group(conn, category.group_id).await?;
    if group.kind != GroupKind::Expense {
        return Err(db::Error::NotFound);
    }
    Ok(category)
}
