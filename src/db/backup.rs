use std::{fs, io, path::Path};

use chrono::Utc;
use sqlx::SqliteConnection;

/// Copies the database to `backups/` beside it, as
/// `<name>-v<version>-<UTC time>.db`.
///
/// The copy is written as `.partial` and renamed when complete, so a `.db`
/// file there is never half-written.
pub async fn create(
    conn: &mut SqliteConnection,
    database: &Path,
    version: i64,
) -> Result<(), sqlx::Error> {
    let dir = database.with_file_name("backups");
    fs::create_dir_all(&dir)?;

    let name = database.file_stem().unwrap_or_default().to_string_lossy();
    let time = Utc::now().format("%Y%m%dT%H%M%SZ");
    let finished = dir.join(format!("{name}-v{version}-{time}.db"));
    let partial = finished.with_extension("partial");

    let target = partial.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "backup path is not valid UTF-8",
        )
    })?;
    sqlx::query("VACUUM INTO ?")
        .bind(target)
        .execute(&mut *conn)
        .await?;

    fs::rename(&partial, &finished)?;
    Ok(())
}
