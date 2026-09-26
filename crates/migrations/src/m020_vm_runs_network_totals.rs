use sea_orm_migration::prelude::*;

/// Per-run network monitoring totals beside `disk_bytes`; existing runs read as zero.
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for name in ["network_rows", "network_bytes"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new("vm_runs"))
                        .add_column(
                            ColumnDef::new(Alias::new(name))
                                .big_integer()
                                .not_null()
                                .default(0),
                        )
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for name in ["network_rows", "network_bytes"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new("vm_runs"))
                        .drop_column(Alias::new(name))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
