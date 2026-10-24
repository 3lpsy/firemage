use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("outbound_migration"))
                    .col(
                        ColumnDef::new(Alias::new("id"))
                            .integer()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Alias::new("version")).integer().not_null())
                    .col(
                        ColumnDef::new(Alias::new("journal_digest"))
                            .text()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Alias::new("config_digest"))
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("completed")).boolean().not_null())
                    .col(
                        ColumnDef::new(Alias::new("snapshot_routes"))
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("outbound_migration"))
                    .to_owned(),
            )
            .await
    }
}
