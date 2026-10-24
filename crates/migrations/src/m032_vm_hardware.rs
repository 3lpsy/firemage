use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table.table(Alias::new("vm_hardware"));
        table.col(
            ColumnDef::new(Alias::new("vm_id"))
                .text()
                .not_null()
                .primary_key(),
        );
        table.col(ColumnDef::new(Alias::new("owner_id")).text().not_null());
        table.col(ColumnDef::new(Alias::new("desired")).text().not_null());
        table.col(ColumnDef::new(Alias::new("endpoints")).text().not_null());
        table.col(
            ColumnDef::new(Alias::new("revision"))
                .big_integer()
                .not_null(),
        );
        table.col(
            ColumnDef::new(Alias::new("generation"))
                .big_integer()
                .not_null(),
        );
        table.col(
            ColumnDef::new(Alias::new("usb_id_high_water"))
                .big_integer()
                .not_null(),
        );
        table.col(ColumnDef::new(Alias::new("pending")).boolean().not_null());
        table.col(ColumnDef::new(Alias::new("error")).text());
        table.col(
            ColumnDef::new(Alias::new("updated_at_ms"))
                .big_integer()
                .not_null(),
        );
        table.foreign_key(
            ForeignKey::create()
                .from(Alias::new("vm_hardware"), Alias::new("vm_id"))
                .to(Alias::new("vms"), Alias::new("id"))
                .on_delete(ForeignKeyAction::Cascade),
        );
        table.foreign_key(
            ForeignKey::create()
                .from(Alias::new("vm_hardware"), Alias::new("owner_id"))
                .to(Alias::new("users"), Alias::new("id"))
                .on_delete(ForeignKeyAction::Restrict),
        );
        manager.create_table(table.to_owned()).await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Alias::new("vm_hardware")).to_owned())
            .await
    }
}
