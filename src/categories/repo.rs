use sqlx::{Sqlite, SqliteConnection, Transaction};

use super::{
    model::{
        self, Category, CategoryGroup, GroupKind, GroupWithCategories, KindChangeError,
        NewCategory, NewCategoryGroup,
    },
    starter,
};
use crate::{
    db,
    kernel::{CategoryGroupId, CategoryId, Name},
};

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    KindChange(#[from] KindChangeError),
    #[error(transparent)]
    Db(#[from] db::Error),
}

impl From<sqlx::Error> for UpdateError {
    fn from(err: sqlx::Error) -> Self {
        UpdateError::Db(err.into())
    }
}

struct GroupRow {
    id: CategoryGroupId,
    name: String,
    kind: String,
    archived: bool,
}

impl GroupRow {
    fn into_group(self) -> Result<CategoryGroup, db::Error> {
        let id = self.id;
        let corrupt = |what: &str| db::Error::Corrupt(format!("category group {id}: {what}"));

        Ok(CategoryGroup {
            id,
            name: Name::new(&self.name).ok_or_else(|| corrupt("blank name"))?,
            kind: self.kind.parse().map_err(|_| corrupt("unknown kind"))?,
            archived: self.archived,
        })
    }
}

struct CategoryRow {
    id: CategoryId,
    group_id: CategoryGroupId,
    name: String,
    archived: bool,
}

impl CategoryRow {
    fn into_category(self) -> Result<Category, db::Error> {
        let id = self.id;

        Ok(Category {
            id,
            group_id: self.group_id,
            name: Name::new(&self.name)
                .ok_or_else(|| db::Error::Corrupt(format!("category {id}: blank name")))?,
            archived: self.archived,
        })
    }
}

pub async fn get_group(
    conn: &mut SqliteConnection,
    id: CategoryGroupId,
) -> Result<CategoryGroup, db::Error> {
    sqlx::query_as!(
        GroupRow,
        r#"SELECT id AS "id: CategoryGroupId", name, kind, archived AS "archived: bool"
           FROM category_groups
           WHERE id = ?"#,
        id.get(),
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(db::Error::NotFound)?
    .into_group()
}

pub async fn insert_group(
    conn: &mut SqliteConnection,
    new: &NewCategoryGroup,
) -> Result<CategoryGroupId, db::Error> {
    let id = sqlx::query_scalar!(
        r#"INSERT INTO category_groups (name, kind) VALUES (?, ?)
           RETURNING id AS "id!: CategoryGroupId""#,
        new.name.as_str(),
        new.kind.as_str(),
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(id)
}

/// Every group with its categories, including archived ones, sorted by name.
pub async fn list_all(conn: &mut SqliteConnection) -> Result<Vec<GroupWithCategories>, db::Error> {
    // Categories are read first, so that every category's group is there.
    let categories = list_categories(conn).await?;
    let groups = list_groups(conn).await?;

    Ok(groups
        .into_iter()
        .map(|group| GroupWithCategories {
            categories: categories
                .iter()
                .filter(|category| category.group_id == group.id)
                .cloned()
                .collect(),
            group,
        })
        .collect())
}

/// Adds the starter set, unless there are any groups already.
pub async fn insert_starter_set(tx: &mut Transaction<'_, Sqlite>) -> Result<(), db::Error> {
    if !list_groups(tx).await?.is_empty() {
        return Ok(());
    }

    for (group, names) in starter::groups() {
        let group_id = insert_group(tx, &group).await?;
        for name in names {
            insert(tx, &NewCategory { group_id, name }).await?;
        }
    }
    Ok(())
}

async fn list_groups(conn: &mut SqliteConnection) -> Result<Vec<CategoryGroup>, db::Error> {
    sqlx::query_as!(
        GroupRow,
        r#"SELECT id AS "id: CategoryGroupId", name, kind, archived AS "archived: bool"
           FROM category_groups
           ORDER BY name"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(GroupRow::into_group)
    .collect()
}

pub async fn update_group(
    tx: &mut Transaction<'_, Sqlite>,
    group: &CategoryGroup,
) -> Result<(), UpdateError> {
    let stored = group_kind(tx, group.id).await?;
    model::check_kind_unchanged(stored, group.kind)?;

    sqlx::query!(
        "UPDATE category_groups SET name = ?, archived = ? WHERE id = ?",
        group.name.as_str(),
        group.archived,
        group.id.get(),
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

async fn group_kind(
    conn: &mut SqliteConnection,
    id: CategoryGroupId,
) -> Result<GroupKind, db::Error> {
    let kind = sqlx::query_scalar!("SELECT kind FROM category_groups WHERE id = ?", id.get())
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(db::Error::NotFound)?;

    kind.parse()
        .map_err(|_| db::Error::Corrupt(format!("category group {id}: unknown kind")))
}

pub async fn get(conn: &mut SqliteConnection, id: CategoryId) -> Result<Category, db::Error> {
    sqlx::query_as!(
        CategoryRow,
        r#"SELECT id AS "id: CategoryId", group_id AS "group_id: CategoryGroupId",
                  name, archived AS "archived: bool"
           FROM categories
           WHERE id = ?"#,
        id.get(),
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(db::Error::NotFound)?
    .into_category()
}

/// Whether a category is archived, either itself or through its group (0009).
pub async fn is_archived(conn: &mut SqliteConnection, id: CategoryId) -> Result<bool, db::Error> {
    sqlx::query_scalar!(
        r#"SELECT (c.archived OR g.archived) AS "archived!: bool"
           FROM categories c
           JOIN category_groups g ON g.id = c.group_id
           WHERE c.id = ?"#,
        id,
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(db::Error::NotFound)
}

pub async fn insert(
    conn: &mut SqliteConnection,
    new: &NewCategory,
) -> Result<CategoryId, db::Error> {
    let id = sqlx::query_scalar!(
        r#"INSERT INTO categories (group_id, name) VALUES (?, ?)
           RETURNING id AS "id!: CategoryId""#,
        new.group_id.get(),
        new.name.as_str(),
    )
    .fetch_one(&mut *conn)
    .await?;

    Ok(id)
}

async fn list_categories(conn: &mut SqliteConnection) -> Result<Vec<Category>, db::Error> {
    sqlx::query_as!(
        CategoryRow,
        r#"SELECT id AS "id: CategoryId", group_id AS "group_id: CategoryGroupId",
                  name, archived AS "archived: bool"
           FROM categories
           ORDER BY name"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(CategoryRow::into_category)
    .collect()
}

pub async fn update(
    tx: &mut Transaction<'_, Sqlite>,
    category: &Category,
) -> Result<(), UpdateError> {
    let stored_group = sqlx::query_scalar!(
        r#"SELECT group_id AS "group_id: CategoryGroupId" FROM categories WHERE id = ?"#,
        category.id.get(),
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(db::Error::NotFound)?;

    if stored_group != category.group_id {
        let from = group_kind(tx, stored_group).await?;
        let to = group_kind(tx, category.group_id).await?;
        model::check_kind_unchanged(from, to)?;
    }

    sqlx::query!(
        "UPDATE categories SET group_id = ?, name = ?, archived = ? WHERE id = ?",
        category.group_id.get(),
        category.name.as_str(),
        category.archived,
        category.id.get(),
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}
