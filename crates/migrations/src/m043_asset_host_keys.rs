use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("asset_host_keys"))
                    .col(ColumnDef::new(Alias::new("owner_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("asset_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("host")).text().not_null())
                    .col(ColumnDef::new(Alias::new("port")).integer().not_null())
                    .col(ColumnDef::new(Alias::new("public_key")).text().not_null())
                    .primary_key(
                        Index::create()
                            .col(Alias::new("owner_id"))
                            .col(Alias::new("asset_id"))
                            .col(Alias::new("host"))
                            .col(Alias::new("port")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("asset_host_keys"), Alias::new("owner_id"))
                            .to(Alias::new("users"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("asset_host_keys"), Alias::new("asset_id"))
                            .to(Alias::new("file_assets"), Alias::new("id"))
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
                    .table(Alias::new("asset_host_keys"))
                    .to_owned(),
            )
            .await
    }
}
