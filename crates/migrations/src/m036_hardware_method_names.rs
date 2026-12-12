use sea_orm_migration::{
    prelude::*,
    sea_orm::{ConnectionTrait, TransactionTrait, TryGetable},
};
use serde_json::Value;

/// Rows per page while rewriting stored hardware documents.
const PAGE: u64 = 500;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        convert(manager, true).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        convert(manager, false).await
    }
}

/// Replaces the combined `usb` backend with access methods in devices, endpoints and events.
async fn convert(manager: &SchemaManager<'_>, up: bool) -> Result<(), DbErr> {
    let transaction = manager.get_connection().begin().await?;
    let (old, new) = if up {
        ("usb", "usbmuxd")
    } else {
        ("usbmuxd", "usb")
    };
    rewrite::<String, _>(
        &transaction,
        "hardware_devices",
        "id",
        "identity",
        "backend",
        |identity, current| {
            let next = device_backend(&identity, up)?;
            Ok((next != current).then_some(next))
        },
    )
    .await?;
    rewrite::<String, _>(
        &transaction,
        "vm_hardware",
        "vm_id",
        "endpoints",
        "endpoints",
        |value, _| rename(value, old, new, Ok),
    )
    .await?;
    let (old, new) = if up {
        ("backend", "method")
    } else {
        ("method", "backend")
    };
    rewrite::<i64, _>(
        &transaction,
        "hardware_events",
        "id",
        "detail",
        "detail",
        |value, _| {
            let raw = value
                .get("raw_usb")
                .is_some_and(|transfers| !transfers.is_null());
            rename(value, old, new, |name| event_name(name, raw, up))
        },
    )
    .await?;
    transaction.commit().await
}

/// Pages rows by primary key and writes `target` when `change` returns a new value.
async fn rewrite<K, F>(
    db: &impl ConnectionTrait,
    table: &str,
    primary: &str,
    source: &str,
    target: &str,
    change: F,
) -> Result<(), DbErr>
where
    K: TryGetable + Into<sea_orm_migration::sea_orm::Value> + Clone,
    F: Fn(Value, String) -> Result<Option<String>, DbErr>,
{
    let backend = db.get_database_backend();
    let mut last: Option<K> = None;
    loop {
        let mut select = Query::select();
        select
            .columns([Alias::new(primary), Alias::new(source)])
            .from(Alias::new(table))
            .order_by(Alias::new(primary), Order::Asc)
            .limit(PAGE);
        if source != target {
            select.column(Alias::new(target));
        }
        if let Some(key) = last.clone() {
            select.and_where(Expr::col(Alias::new(primary)).gt(key));
        }
        let rows = db.query_all_raw(backend.build(&select)).await?;
        for row in &rows {
            let key: K = row.try_get("", primary)?;
            let document: String = row.try_get("", source)?;
            let value = serde_json::from_str(&document)
                .map_err(|error| DbErr::Custom(error.to_string()))?;
            if let Some(next) = change(value, row.try_get("", target)?)? {
                let update = Query::update()
                    .table(Alias::new(table))
                    .value(Alias::new(target), next)
                    .and_where(Expr::col(Alias::new(primary)).eq(key.clone()))
                    .to_owned();
                db.execute_raw(backend.build(&update)).await?;
            }
            last = Some(key);
        }
        if rows.len() < PAGE as usize {
            return Ok(());
        }
    }
}

/// Moves `old` to `new` with a converted value; documents without `old` are already converted.
fn rename(
    mut value: Value,
    old: &str,
    new: &str,
    convert: impl Fn(Value) -> Result<Value, DbErr>,
) -> Result<Option<String>, DbErr> {
    let object = value
        .as_object_mut()
        .ok_or_else(|| invalid("hardware document"))?;
    let Some(previous) = object.remove(old) else {
        return Ok(None);
    };
    if object.contains_key(new) {
        return Err(invalid(&format!(
            "hardware document with both {old} and {new}"
        )));
    }
    object.insert(new.into(), convert(previous)?);
    Ok(Some(value.to_string()))
}

/// Stored device column: the identity's method going up, the combined `usb` name going down.
fn device_backend(identity: &Value, up: bool) -> Result<String, DbErr> {
    let method = match identity.get("kind").and_then(Value::as_str) {
        Some("usbmuxd" | "ios") => "usbmuxd",
        Some("raw-usb") => "raw-usb",
        Some("bluetooth") => "bluetooth",
        _ => return Err(invalid("hardware identity")),
    };
    let name = if up || method == "bluetooth" {
        method
    } else {
        "usb"
    };
    Ok(Value::from(name).to_string())
}

/// Every raw USB event carries transfer totals; usbmuxd events never do.
fn event_name(name: Value, raw: bool, up: bool) -> Result<Value, DbErr> {
    let next = match (name.as_str(), up) {
        (Some("bluetooth"), _) => "bluetooth",
        (Some("usb"), true) if raw => "raw-usb",
        (Some("usb"), true) => "usbmuxd",
        (Some("raw-usb" | "usbmuxd"), false) => "usb",
        _ => return Err(invalid("hardware event method")),
    };
    Ok(next.into())
}

fn invalid(detail: &str) -> DbErr {
    DbErr::Custom(format!("invalid stored {detail}"))
}
