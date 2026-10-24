use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table.table(Alias::new("service_events")).col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        );
        for name in [
            "owner_id",
            "service_map_id",
            "connection_id",
            "protocol",
            "state",
            "detail",
        ] {
            table.col(ColumnDef::new(Alias::new(name)).text().not_null());
        }
        for name in ["route_id", "vm_id", "run_id"] {
            table.col(ColumnDef::new(Alias::new(name)).text());
        }
        table
            .index(
                Index::create()
                    .name("service_events_connection")
                    .unique()
                    .col(Alias::new("owner_id"))
                    .col(Alias::new("service_map_id"))
                    .col(Alias::new("connection_id")),
            )
            .foreign_key(
                ForeignKey::create()
                    .from(Alias::new("service_events"), Alias::new("service_map_id"))
                    .to(Alias::new("service_maps"), Alias::new("id"))
                    .on_delete(ForeignKeyAction::Cascade),
            );
        manager.create_table(table.to_owned()).await?;
        manager
            .create_index(
                Index::create()
                    .name("service_events_scope")
                    .table(Alias::new("service_events"))
                    .col(Alias::new("owner_id"))
                    .col(Alias::new("service_map_id"))
                    .col(Alias::new("vm_id"))
                    .col(Alias::new("run_id"))
                    .col(Alias::new("id"))
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Alias::new("service_events")).to_owned())
            .await
    }
}
