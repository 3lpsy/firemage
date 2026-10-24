use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table.table(Alias::new("hardware_usb_leases"));
        table.col(
            ColumnDef::new(Alias::new("id"))
                .text()
                .not_null()
                .primary_key(),
        );
        for name in [
            "physical_key",
            "owner_id",
            "vm_id",
            "grant_id",
            "device_id",
            "record",
            "stage",
        ] {
            table.col(ColumnDef::new(Alias::new(name)).text().not_null());
        }
        table.col(ColumnDef::new(Alias::new("run_id")).text().null());
        table.col(ColumnDef::new(Alias::new("error")).text().null());
        for name in ["generation", "updated_at_ms"] {
            table.col(ColumnDef::new(Alias::new(name)).big_integer().not_null());
        }
        table.index(
            Index::create()
                .name("hardware_usb_leases_physical_key")
                .unique()
                .col(Alias::new("physical_key")),
        );
        table.index(
            Index::create()
                .name("hardware_usb_leases_grant")
                .unique()
                .col(Alias::new("vm_id"))
                .col(Alias::new("grant_id")),
        );
        manager.create_table(table.to_owned()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("hardware_usb_leases"))
                    .to_owned(),
            )
            .await
    }
}
