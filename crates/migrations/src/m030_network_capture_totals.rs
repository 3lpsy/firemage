use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("network_capture_totals"))
                    .col(ColumnDef::new(Alias::new("vm_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("scope")).text().not_null())
                    .col(ColumnDef::new(Alias::new("owner_id")).text().not_null())
                    .col(
                        ColumnDef::new(Alias::new("allowed_bytes"))
                            .big_integer()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Alias::new("denied_bytes"))
                            .big_integer()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Alias::new("denied_packets"))
                            .big_integer()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Alias::new("rule_counters"))
                            .text()
                            .not_null(),
                    )
                    .primary_key(
                        Index::create()
                            .col(Alias::new("vm_id"))
                            .col(Alias::new("scope")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("network_capture_totals"), Alias::new("vm_id"))
                            .to(Alias::new("vms"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("network_capture_totals"))
                    .to_owned(),
            )
            .await
    }
}
