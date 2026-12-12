use firemage_migrations::{Migrator, MigratorTrait};
use firemage_orm::users;
use firemage_wire::DatabaseJournal;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectOptions, Database, EntityTrait, QueryFilter, Set,
    sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode},
};

/// Read-only connections a WAL store opens beside its single writer.
const READERS: u32 = 4;

/// The server's only writer and the pool its read-only request paths use. Both are the same
/// connection unless the store was opened with WAL on a file.
#[derive(Clone)]
pub struct Store {
    pub writer: sea_orm::DatabaseConnection,
    pub reader: sea_orm::DatabaseConnection,
}

/// Opens and migrates a database, leaving its journal mode as the file has it.
pub async fn connect(url: &str) -> anyhow::Result<sea_orm::DatabaseConnection> {
    let db = open(url, 1, |options| options).await?;
    Migrator::up(&db, None).await?;
    crate::backfill_run_monitoring(&db).await?;
    Ok(db)
}

/// Opens the server database in `journal` mode. WAL adds read-only connections, so a read no
/// longer waits for a write's lock and fsyncs; an in-memory database keeps one connection.
pub async fn connect_store(url: &str, journal: DatabaseJournal) -> anyhow::Result<Store> {
    let persistent = is_persistent_sqlite(url);
    let mode = match journal {
        DatabaseJournal::Delete => SqliteJournalMode::Delete,
        DatabaseJournal::Wal => SqliteJournalMode::Wal,
    };
    let writer = open(url, 1, move |options| {
        if persistent {
            options.journal_mode(mode)
        } else {
            options
        }
    })
    .await?;
    Migrator::up(&writer, None).await?;
    crate::backfill_run_monitoring(&writer).await?;
    let reader = if persistent && journal == DatabaseJournal::Wal {
        open(url, READERS, |options| options.read_only(true)).await?
    } else {
        writer.clone()
    };
    Ok(Store { writer, reader })
}

/// True for a SQLite URL backed by a file, which WAL, backups and updates require.
pub fn is_persistent_sqlite(url: &str) -> bool {
    let query = url.split_once('?').map_or("", |(_, query)| query);
    url.starts_with("sqlite:")
        && !url.contains(":memory:")
        && !query.split('&').any(|pair| pair == "mode=memory")
}

async fn open(
    url: &str,
    connections: u32,
    sqlite: impl Fn(SqliteConnectOptions) -> SqliteConnectOptions + Send + Sync + 'static,
) -> anyhow::Result<sea_orm::DatabaseConnection> {
    let mut options = ConnectOptions::new(url);
    // SQLite runs in-process, so a pre-acquire ping proves nothing. A query cancelled during that
    // ping closes the pool's only connection, which discards a `sqlite::memory:` database.
    options
        .max_connections(connections)
        .test_before_acquire(false)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(sqlite);
    let mut db = Database::connect(options).await?;
    // Timing only: the statement and its values never leave the callback.
    db.set_metric_callback(|info| firemage_trace_context::database_query(info.elapsed));
    Ok(db)
}
pub async fn user_by_name(
    db: &sea_orm::DatabaseConnection,
    name: &str,
) -> anyhow::Result<Option<users::Model>> {
    Ok(users::Entity::find()
        .filter(users::Column::Username.eq(name))
        .one(db)
        .await?)
}
pub async fn user_by_subject(
    db: &sea_orm::DatabaseConnection,
    sub: &str,
    issuer: &str,
) -> anyhow::Result<Option<users::Model>> {
    Ok(users::Entity::find()
        .filter(users::Column::OidcSubject.eq(sub))
        .filter(users::Column::OidcIssuer.eq(issuer))
        .one(db)
        .await?)
}
pub async fn add_user(
    db: &impl sea_orm::ConnectionTrait,
    username: String,
    password_hash: Option<String>,
    admin: bool,
    oidc_subject: Option<String>,
) -> anyhow::Result<users::Model> {
    add_user_with_issuer(db, username, password_hash, admin, oidc_subject, None).await
}
pub async fn add_user_with_issuer(
    db: &impl sea_orm::ConnectionTrait,
    username: String,
    password_hash: Option<String>,
    admin: bool,
    oidc_subject: Option<String>,
    oidc_issuer: Option<String>,
) -> anyhow::Result<users::Model> {
    Ok(users::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        username: Set(username),
        password_hash: Set(password_hash),
        admin: Set(admin),
        disabled: Set(false),
        oidc_subject: Set(oidc_subject),
        oidc_issuer: Set(oidc_issuer),
    }
    .insert(db)
    .await?)
}
pub async fn users(db: &sea_orm::DatabaseConnection) -> anyhow::Result<Vec<users::Model>> {
    Ok(users::Entity::find().all(db).await?)
}
pub fn now() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(delta) => i64::try_from(delta.as_secs()).unwrap_or(i64::MAX),
        Err(error) => {
            // A fractional second before the epoch lies in the preceding whole second.
            let delta = error.duration();
            let seconds = i128::from(delta.as_secs()) + i128::from(delta.subsec_nanos() != 0);
            i64::try_from(-seconds).unwrap_or(i64::MIN)
        }
    }
}

pub async fn bootstrap(
    db: &sea_orm::DatabaseConnection,
    username: String,
    hash: String,
) -> anyhow::Result<()> {
    use sea_orm::TransactionTrait;
    let transaction = db.begin().await?;
    anyhow::ensure!(
        users::Entity::find().one(&transaction).await?.is_none(),
        "bootstrap requires an empty user database"
    );
    add_user(&transaction, username, Some(hash), true, None).await?;
    transaction.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests;
