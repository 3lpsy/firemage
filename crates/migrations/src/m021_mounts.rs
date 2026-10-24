use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("mounts"))
                    .col(
                        ColumnDef::new(Alias::new("id"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Alias::new("owner_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("name")).text().not_null())
                    .col(
                        ColumnDef::new(Alias::new("revision"))
                            .big_integer()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("spec")).text().not_null())
                    .col(
                        ColumnDef::new(Alias::new("source_identity"))
                            .text()
                            .not_null(),
                    )
                    .index(
                        Index::create()
                            .name("mounts_owner_id_name")
                            .unique()
                            .col(Alias::new("owner_id"))
                            .col(Alias::new("name")),
                    )
                    .index(
                        Index::create()
                            .name("mounts_source_identity")
                            .unique()
                            .col(Alias::new("source_identity")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("mounts"), Alias::new("owner_id"))
                            .to(Alias::new("users"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Alias::new("mounts")).to_owned())
            .await
    }
}
