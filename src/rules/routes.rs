use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;

use super::{
    model::{Match, NewRule, Pattern, Rule},
    repo,
};
use crate::{
    categories::{self, Category, GroupWithCategories},
    db,
    kernel::{CategoryId, Money, RuleId, TransactionId},
    transactions::{self, repo::SaveError},
    web::{AppState, Error, render},
};

/// How many matching transactions to list. The count is always complete.
const MAX_MATCHES_SHOWN: usize = 50;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/rules", get(list).post(create))
        .route("/rules/new", get(new))
        .route("/rules/{id}", get(edit).post(save))
        .route("/rules/{id}/delete", post(delete))
}

/// Used to add and to edit a rule.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RuleForm {
    pattern: String,
    category: String,
    /// Browsers send a checkbox only if it is ticked.
    overwrite: Option<String>,
    /// The transaction this rule was started from, to go back to.
    transaction: String,
    /// If it was started from the uncategorized page: how many rows that page
    /// had skipped, to go back to it (0021).
    uncategorized: String,
    /// Only the Save button sends this. Preview doesn't.
    save: Option<String>,
}

#[derive(Debug, Default)]
struct RuleErrors {
    pattern: Option<&'static str>,
    category: Option<&'static str>,
}

impl RuleForm {
    fn category_id(&self) -> Option<CategoryId> {
        self.category.parse().ok().map(CategoryId::new)
    }

    fn parse(&self) -> Result<NewRule, RuleErrors> {
        match (Pattern::new(&self.pattern), self.category_id()) {
            (Some(pattern), Some(category_id)) => Ok(NewRule {
                pattern,
                category_id,
            }),
            (pattern, category_id) => Err(RuleErrors {
                pattern: pattern.is_none().then_some("Enter some text."),
                category: category_id.is_none().then_some("Choose a category."),
            }),
        }
    }
}

/// A rule as the list shows it.
struct Row {
    rule: Rule,
    category: Category,
    is_archived: bool,
}

#[derive(Template)]
#[template(path = "rules/list.html")]
struct ListPage {
    rows: Vec<Row>,
}

#[derive(Template)]
#[template(path = "rules/form.html")]
struct FormPage {
    /// `None` for a new rule.
    id: Option<RuleId>,
    form: RuleForm,
    errors: RuleErrors,
    groups: Vec<GroupWithCategories>,
    /// `None` if there is no text to look for.
    matches: Option<Vec<Match>>,
}

impl FormPage {
    fn category_name(&self, id: &Option<CategoryId>) -> String {
        id.and_then(|id| find_category(&self.groups, id))
            .map_or_else(String::new, |(category, _)| category.name.to_string())
    }
}

#[derive(Debug, Deserialize)]
struct NewQuery {
    transaction: Option<i64>,
    uncategorized: Option<usize>,
}

async fn list(State(state): State<AppState>) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    // Categories are read second, so that every rule's category is there.
    let rules = repo::list_all(&mut conn).await?;
    let groups = categories::repo::list_all(&mut conn).await?;

    let rows = rules
        .into_iter()
        .map(|rule| {
            let (category, is_archived) = find_category(&groups, rule.category_id)
                .ok_or_else(|| db::Error::Corrupt(format!("rule {}: no category", rule.id)))?;
            Ok(Row {
                category: category.clone(),
                is_archived,
                rule,
            })
        })
        .collect::<Result<_, db::Error>>()?;

    render(&ListPage { rows })
}

/// An empty form, or one filled in from a transaction.
async fn new(
    State(state): State<AppState>,
    Query(query): Query<NewQuery>,
) -> Result<Html<String>, Error> {
    let mut form = RuleForm::default();
    if let Some(id) = query.transaction {
        let mut conn = state.pool.acquire().await?;
        let txn = transactions::repo::get(&mut conn, TransactionId::new(id)).await?;
        form.pattern = txn.payee;
        form.category = match txn.allocation.lines()[0].category_id {
            Some(category_id) => category_id.to_string(),
            None => String::new(),
        };
        form.transaction = id.to_string();
    }
    if let Some(skip) = query.uncategorized {
        form.uncategorized = skip.to_string();
    }
    form_page(&state, None, form, RuleErrors::default()).await
}

async fn edit(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    let rule = repo::get(&mut conn, RuleId::new(id)).await?;
    drop(conn);

    let form = RuleForm {
        pattern: rule.pattern.to_string(),
        category: rule.category_id.to_string(),
        ..Default::default()
    };
    form_page(&state, Some(rule.id), form, RuleErrors::default()).await
}

async fn create(
    State(state): State<AppState>,
    Form(form): Form<RuleForm>,
) -> Result<Response, Error> {
    submit(&state, None, form).await
}

async fn save(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<RuleForm>,
) -> Result<Response, Error> {
    submit(&state, Some(RuleId::new(id)), form).await
}

async fn delete(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Redirect, Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    repo::delete(&mut tx, RuleId::new(id)).await?;
    tx.commit().await?;
    Ok(Redirect::to("/rules"))
}

/// Previews or saves the form, for a new rule or an existing one.
async fn submit(state: &AppState, id: Option<RuleId>, form: RuleForm) -> Result<Response, Error> {
    if form.save.is_none() {
        let page = form_page(state, id, form, RuleErrors::default()).await?;
        return Ok(page.into_response());
    }

    let errors = match form.parse() {
        Err(errors) => errors,
        Ok(new) => match save_and_apply(state, id, new, form.overwrite.is_some()).await {
            Ok(()) => {
                let address = return_address(state, &form).await?;
                return Ok(Redirect::to(&address).into_response());
            }
            Err(SaveError::Archived(_)) => RuleErrors {
                category: Some("That category is archived. Choose another one."),
                ..Default::default()
            },
            Err(SaveError::Db(db::Error::Conflict(_))) => RuleErrors {
                pattern: Some("Another rule already has this text."),
                ..Default::default()
            },
            Err(SaveError::Db(err)) => return Err(err.into()),
        },
    };

    let page = form_page(state, id, form, errors).await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

async fn save_and_apply(
    state: &AppState,
    id: Option<RuleId>,
    new: NewRule,
    overwrite: bool,
) -> Result<(), SaveError> {
    let mut tx = db::begin_write(&state.pool).await?;
    if categories::repo::is_archived(&mut tx, new.category_id).await? {
        return Err(transactions::ArchivedError::Category(new.category_id).into());
    }

    let rule = match id {
        Some(id) => {
            let rule = new.into_rule(id);
            repo::update(&mut tx, &rule).await?;
            rule
        }
        None => {
            let id = repo::insert(&mut tx, &new).await?;
            new.into_rule(id)
        }
    };
    repo::apply(&mut tx, &rule, overwrite).await?;
    tx.commit().await?;
    Ok(())
}

/// Where to go after saving: back to the uncategorized page or the transaction
/// that the rule was started from, or to the list.
async fn return_address(state: &AppState, form: &RuleForm) -> Result<String, Error> {
    if let Ok(skip) = form.uncategorized.parse::<usize>() {
        return Ok(format!("/uncategorized?skip={skip}"));
    }
    let Ok(id) = form.transaction.parse() else {
        return Ok("/rules".to_owned());
    };
    let mut conn = state.pool.acquire().await?;
    match transactions::repo::get(&mut conn, TransactionId::new(id)).await {
        Ok(txn) => Ok(format!(
            "/transactions?month={}#transaction-{id}",
            txn.month()
        )),
        Err(db::Error::NotFound) => Ok("/rules".to_owned()),
        Err(err) => Err(err.into()),
    }
}

async fn form_page(
    state: &AppState,
    id: Option<RuleId>,
    form: RuleForm,
    errors: RuleErrors,
) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    if let Some(id) = id {
        repo::get(&mut conn, id).await?; // Not found if it was deleted.
    }
    let matches = match Pattern::new(&form.pattern) {
        Some(pattern) => {
            let overwrite = form.overwrite.is_some();
            Some(repo::list_matches(&mut conn, id, &pattern, form.category_id(), overwrite).await?)
        }
        None => None,
    };
    let groups = categories::repo::list_all(&mut conn).await?;
    render(&FormPage {
        id,
        form,
        errors,
        groups,
        matches,
    })
}

/// A category, and whether it is archived.
fn find_category(groups: &[GroupWithCategories], id: CategoryId) -> Option<(&Category, bool)> {
    groups.iter().find_map(|group| {
        let category = group.categories.iter().find(|c| c.id == id)?;
        Some((category, group.is_archived(category)))
    })
}
