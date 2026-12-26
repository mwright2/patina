use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;

use super::{
    model::{
        Category, CategoryGroup, GroupKind, GroupWithCategories, NewCategory, NewCategoryGroup,
    },
    repo::{self, UpdateError},
};
use crate::{
    db,
    kernel::{CategoryGroupId, CategoryId, Name},
    web::{AppState, Error, render},
};

const ENTER_NAME: &str = "Enter a name.";
const GROUP_NAME_TAKEN: &str = "Another group already has this name.";
const CATEGORY_NAME_TAKEN: &str = "Another category already has this name.";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/categories", get(list).post(create))
        .route("/categories/{id}", get(edit).post(save))
        .route("/categories/starter", post(add_starter_set))
        .route("/category-groups", post(create_group))
        .route("/category-groups/{id}", get(edit_group).post(save_group))
}

/// Used to add and to edit a group. Editing doesn't send a kind, because it
/// can't change (0009).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct GroupForm {
    name: String,
    kind: String,
    /// Browsers send a checkbox only if it is ticked.
    archived: Option<String>,
}

#[derive(Debug, Default)]
struct GroupErrors {
    name: Option<&'static str>,
    kind: Option<&'static str>,
}

impl GroupForm {
    fn parse(&self) -> Result<NewCategoryGroup, GroupErrors> {
        match (Name::new(&self.name), self.kind.parse()) {
            (Some(name), Ok(kind)) => Ok(NewCategoryGroup { name, kind }),
            (name, kind) => Err(GroupErrors {
                name: name.is_none().then_some(ENTER_NAME),
                kind: kind.is_err().then_some("Choose a kind."),
            }),
        }
    }
}

/// Used to add and to edit a category.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CategoryForm {
    name: String,
    group: String,
    archived: Option<String>,
}

#[derive(Debug, Default)]
struct CategoryErrors {
    name: Option<&'static str>,
    group: Option<&'static str>,
}

impl CategoryForm {
    fn parse(&self) -> Result<NewCategory, CategoryErrors> {
        match (Name::new(&self.name), self.group.parse()) {
            (Some(name), Ok(group)) => Ok(NewCategory {
                name,
                group_id: CategoryGroupId::new(group),
            }),
            (name, group) => Err(CategoryErrors {
                name: name.is_none().then_some(ENTER_NAME),
                group: group.is_err().then_some("Choose a group."),
            }),
        }
    }

    fn chose(&self, id: CategoryGroupId) -> bool {
        self.group == id.to_string()
    }
}

/// The list page has a form for each, and at most one was sent.
#[derive(Default)]
struct Forms {
    category: CategoryForm,
    category_errors: CategoryErrors,
    group: GroupForm,
    group_errors: GroupErrors,
}

#[derive(Template)]
#[template(path = "categories/list.html")]
struct ListPage {
    groups: Vec<GroupWithCategories>,
    any_archived: bool,
    forms: Forms,
}

#[derive(Template)]
#[template(path = "categories/edit.html")]
struct EditPage {
    category: Category,
    /// Where it can move: the active groups of the same kind, and its own.
    groups: Vec<CategoryGroup>,
    form: CategoryForm,
    errors: CategoryErrors,
}

#[derive(Template)]
#[template(path = "categories/edit_group.html")]
struct EditGroupPage {
    group: CategoryGroup,
    form: GroupForm,
    errors: GroupErrors,
}

async fn list(State(state): State<AppState>) -> Result<Html<String>, Error> {
    list_page(&state, Forms::default()).await
}

async fn add_starter_set(State(state): State<AppState>) -> Result<Redirect, Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    repo::insert_starter_set(&mut tx).await?;
    tx.commit().await?;
    Ok(Redirect::to("/categories"))
}

async fn create(
    State(state): State<AppState>,
    Form(form): Form<CategoryForm>,
) -> Result<Response, Error> {
    let errors = match form.parse() {
        Err(errors) => errors,
        Ok(new) => match insert(&state, &new).await {
            Ok(()) => return Ok(Redirect::to("/categories").into_response()),
            Err(db::Error::Conflict(_)) => CategoryErrors {
                name: Some(CATEGORY_NAME_TAKEN),
                ..Default::default()
            },
            Err(err) => return Err(err.into()),
        },
    };

    let forms = Forms {
        category: form,
        category_errors: errors,
        ..Default::default()
    };
    Ok(rejected(list_page(&state, forms).await?))
}

async fn create_group(
    State(state): State<AppState>,
    Form(form): Form<GroupForm>,
) -> Result<Response, Error> {
    let errors = match form.parse() {
        Err(errors) => errors,
        Ok(new) => match insert_group(&state, &new).await {
            Ok(()) => return Ok(Redirect::to("/categories").into_response()),
            Err(db::Error::Conflict(_)) => GroupErrors {
                name: Some(GROUP_NAME_TAKEN),
                ..Default::default()
            },
            Err(err) => return Err(err.into()),
        },
    };

    let forms = Forms {
        group: form,
        group_errors: errors,
        ..Default::default()
    };
    Ok(rejected(list_page(&state, forms).await?))
}

async fn edit(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    let category = repo::get(&mut conn, CategoryId::new(id)).await?;
    drop(conn);

    let form = CategoryForm {
        name: category.name.to_string(),
        group: category.group_id.to_string(),
        archived: category.archived.then(String::new),
    };
    edit_page(&state, category, form, CategoryErrors::default()).await
}

async fn save(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<CategoryForm>,
) -> Result<Response, Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    let stored = repo::get(&mut tx, CategoryId::new(id)).await?;

    let errors = match form.parse() {
        Err(errors) => errors,
        Ok(NewCategory { group_id, name }) => {
            let category = Category {
                id: stored.id,
                group_id,
                name,
                archived: form.archived.is_some(),
            };
            match repo::update(&mut tx, &category).await {
                Ok(()) => {
                    tx.commit().await?;
                    return Ok(Redirect::to("/categories").into_response());
                }
                Err(UpdateError::KindChange(_)) => CategoryErrors {
                    group: Some("Choose a group of the same kind."),
                    ..Default::default()
                },
                Err(UpdateError::Db(db::Error::Conflict(_))) => CategoryErrors {
                    name: Some(CATEGORY_NAME_TAKEN),
                    ..Default::default()
                },
                Err(UpdateError::Db(err)) => return Err(err.into()),
            }
        }
    };
    drop(tx); // Rolls back, and frees the write lock before the page is built.

    Ok(rejected(edit_page(&state, stored, form, errors).await?))
}

async fn edit_group(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    let group = repo::get_group(&mut conn, CategoryGroupId::new(id)).await?;

    let form = GroupForm {
        name: group.name.to_string(),
        kind: String::new(),
        archived: group.archived.then(String::new),
    };
    render(&EditGroupPage {
        group,
        form,
        errors: GroupErrors::default(),
    })
}

async fn save_group(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<GroupForm>,
) -> Result<Response, Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    let stored = repo::get_group(&mut tx, CategoryGroupId::new(id)).await?;

    let problem = match Name::new(&form.name) {
        None => ENTER_NAME,
        Some(name) => {
            let group = CategoryGroup {
                name,
                archived: form.archived.is_some(),
                ..stored.clone()
            };
            match repo::update_group(&mut tx, &group).await {
                Ok(()) => {
                    tx.commit().await?;
                    return Ok(Redirect::to("/categories").into_response());
                }
                Err(UpdateError::Db(db::Error::Conflict(_))) => GROUP_NAME_TAKEN,
                Err(UpdateError::Db(err)) => return Err(err.into()),
                // The kind is copied from the stored group.
                Err(UpdateError::KindChange(err)) => return Err(Error::Internal(err.into())),
            }
        }
    };

    Ok(rejected(render(&EditGroupPage {
        group: stored,
        form,
        errors: GroupErrors {
            name: Some(problem),
            ..Default::default()
        },
    })?))
}

fn rejected(page: Html<String>) -> Response {
    (StatusCode::UNPROCESSABLE_ENTITY, page).into_response()
}

async fn insert(state: &AppState, new: &NewCategory) -> Result<(), db::Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    repo::insert(&mut tx, new).await?;
    tx.commit().await?;
    Ok(())
}

async fn insert_group(state: &AppState, new: &NewCategoryGroup) -> Result<(), db::Error> {
    let mut tx = db::begin_write(&state.pool).await?;
    repo::insert_group(&mut tx, new).await?;
    tx.commit().await?;
    Ok(())
}

async fn list_page(state: &AppState, forms: Forms) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    let groups = repo::list_all(&mut conn).await?;
    let any_archived = groups
        .iter()
        .any(|g| g.group.archived || g.categories.iter().any(|c| c.archived));
    render(&ListPage {
        groups,
        any_archived,
        forms,
    })
}

async fn edit_page(
    state: &AppState,
    category: Category,
    form: CategoryForm,
    errors: CategoryErrors,
) -> Result<Html<String>, Error> {
    let mut conn = state.pool.acquire().await?;
    let own = repo::get_group(&mut conn, category.group_id).await?;
    let groups = repo::list_all(&mut conn)
        .await?
        .into_iter()
        .map(|g| g.group)
        .filter(|group| group.id == own.id || (group.kind == own.kind && !group.archived))
        .collect();
    render(&EditPage {
        category,
        groups,
        form,
        errors,
    })
}
