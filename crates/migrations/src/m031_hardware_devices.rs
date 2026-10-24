use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table.table(Alias::new("hardware_devices"));
        table.col(
            ColumnDef::new(Alias::new("id"))
                .text()
                .not_null()
                .primary_key(),
        );
        table.col(ColumnDef::new(Alias::new("alias")).text().not_null());
        table.col(ColumnDef::new(Alias::new("backend")).text().not_null());
        table.col(ColumnDef::new(Alias::new("identity")).text().not_null());
        table.col(ColumnDef::new(Alias::new("lifetime")).text().not_null());
        table.col(ColumnDef::new(Alias::new("observation")).text().not_null());
        table.col(
            ColumnDef::new(Alias::new("revision"))
                .big_integer()
                .not_null(),
        );
        table.col(
            ColumnDef::new(Alias::new("created_at_ms"))
                .big_integer()
                .not_null(),
        );
        table.col(
            ColumnDef::new(Alias::new("updated_at_ms"))
                .big_integer()
                .not_null(),
        );
        table.index(
            Index::create()
                .name("hardware_devices_alias")
                .unique()
                .col(Alias::new("alias")),
        );
        table.index(
            Index::create()
                .name("hardware_devices_identity")
                .unique()
                .col(Alias::new("identity")),
        );
        manager.create_table(table.to_owned()).await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("hardware_devices"))
                    .to_owned(),
            )
            .await
    }
}
