use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table.table(Alias::new("hardware_events"));
        table.col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .primary_key()
                .auto_increment(),
        );
        table.col(ColumnDef::new(Alias::new("event_id")).text().not_null());
        table.col(ColumnDef::new(Alias::new("owner_id")).text().not_null());
        table.col(ColumnDef::new(Alias::new("vm_id")).text().not_null());
        table.col(ColumnDef::new(Alias::new("run_id")).text());
        table.col(ColumnDef::new(Alias::new("device_id")).text());
        table.col(ColumnDef::new(Alias::new("detail")).text().not_null());
        table.index(
            Index::create()
                .name("hardware_events_event")
                .unique()
                .col(Alias::new("event_id")),
        );
        table.foreign_key(
            ForeignKey::create()
                .from(Alias::new("hardware_events"), Alias::new("vm_id"))
                .to(Alias::new("vms"), Alias::new("id"))
                .on_delete(ForeignKeyAction::Cascade),
        );
        manager.create_table(table.to_owned()).await?;
        manager
            .create_index(
                Index::create()
                    .name("hardware_events_scope")
                    .table(Alias::new("hardware_events"))
                    .col(Alias::new("owner_id"))
                    .col(Alias::new("vm_id"))
                    .col(Alias::new("id"))
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("hardware_events"))
                    .to_owned(),
            )
            .await
    }
}
