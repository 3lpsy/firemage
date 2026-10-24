use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("resource_sources"))
                    .col(
                        ColumnDef::new(Alias::new("resource_kind"))
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("resource_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("owner_id")).text().not_null())
                    .col(
                        ColumnDef::new(Alias::new("revision"))
                            .big_integer()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("source")).text().not_null())
                    .col(ColumnDef::new(Alias::new("incarnation")).text().not_null())
                    .primary_key(
                        Index::create()
                            .col(Alias::new("resource_kind"))
                            .col(Alias::new("resource_id")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("resource_sources"), Alias::new("owner_id"))
                            .to(Alias::new("users"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("resource_sources"))
                    .to_owned(),
            )
            .await
    }
}
