use anyhow::Result;
use std::path::Path;
use tokio::sync::OnceCell;

// A closed SQLite image has no live journal or shared connection. Each journey mutates its own copy.
static TEMPLATE: OnceCell<Vec<u8>> = OnceCell::const_new();

pub(crate) async fn create(directory: &Path) -> Result<String> {
    let bytes = TEMPLATE.get_or_try_init(build).await?;
    let path = directory.join("database.sqlite");
    std::fs::write(&path, bytes)?;
    Ok(database_url(&path))
}

async fn build() -> Result<Vec<u8>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("database.sqlite");
    let db = firemage_queries::connect(&database_url(&path)).await?;
    firemage_queries::bootstrap(
        &db,
        "admin".into(),
        firemage_auth::hash_password(crate::support::harness::PASSWORD)?,
    )
    .await?;
    db.close().await?;
    Ok(std::fs::read(path)?)
}

fn database_url(path: &Path) -> String {
    format!("sqlite://{}?mode=rwc", path.display())
}
