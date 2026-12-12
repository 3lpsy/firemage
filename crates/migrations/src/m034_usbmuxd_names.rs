use sea_orm_migration::{
    prelude::*,
    sea_orm::{ConnectionTrait, TransactionTrait},
};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        rename(manager, "ios", "usbmuxd", "ios-device", "usbmuxd").await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        rename(manager, "usbmuxd", "ios", "usbmuxd", "ios-device").await
    }
}

async fn rename(
    manager: &SchemaManager<'_>,
    from: &str,
    to: &str,
    access_from: &str,
    access_to: &str,
) -> Result<(), DbErr> {
    let transaction = manager.get_connection().begin().await?;
    let backend = transaction.get_database_backend();
    for (table, primary, column) in [
        ("hardware_devices", "id", "identity"),
        ("vm_hardware", "vm_id", "desired"),
    ] {
        let select = Query::select()
            .columns([Alias::new(primary), Alias::new(column)])
            .from(Alias::new(table))
            .to_owned();
        for row in transaction.query_all_raw(backend.build(&select)).await? {
            let id: String = row.try_get("", primary)?;
            let raw: String = row.try_get("", column)?;
            let mut value: serde_json::Value =
                serde_json::from_str(&raw).map_err(|error| DbErr::Custom(error.to_string()))?;
            let changed = if column == "identity" {
                if value.get("kind").and_then(|value| value.as_str()) == Some(from) {
                    value["kind"] = to.into();
                    true
                } else {
                    false
                }
            } else {
                let mut changed = false;
                if let Some(grants) = value
                    .get_mut("grants")
                    .and_then(|value| value.as_array_mut())
                {
                    for grant in grants {
                        if grant.get("access").and_then(|value| value.as_str()) == Some(access_from)
                        {
                            grant["access"] = access_to.into();
                            changed = true;
                        }
                    }
                }
                changed
            };
            if changed {
                let update = Query::update()
                    .table(Alias::new(table))
                    .value(Alias::new(column), value.to_string())
                    .and_where(Expr::col(Alias::new(primary)).eq(id))
                    .to_owned();
                transaction.execute_raw(backend.build(&update)).await?;
            }
        }
    }
    transaction.commit().await
}
