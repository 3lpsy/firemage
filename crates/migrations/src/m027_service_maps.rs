use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("service_maps"))
                    .col(
                        ColumnDef::new(Alias::new("id"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Alias::new("owner_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("alias")).text().not_null())
                    .col(
                        ColumnDef::new(Alias::new("revision"))
                            .big_integer()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("spec")).text().not_null())
                    .col(ColumnDef::new(Alias::new("transport")).text().not_null())
                    .col(ColumnDef::new(Alias::new("address")).text().not_null())
                    .col(ColumnDef::new(Alias::new("port")).integer().not_null())
                    .index(
                        Index::create()
                            .name("service_maps_owner_alias")
                            .unique()
                            .col(Alias::new("owner_id"))
                            .col(Alias::new("alias")),
                    )
                    .index(
                        Index::create()
                            .name("service_maps_listener")
                            .unique()
                            .col(Alias::new("transport"))
                            .col(Alias::new("address"))
                            .col(Alias::new("port")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("service_maps"), Alias::new("owner_id"))
                            .to(Alias::new("users"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Alias::new("service_maps")).to_owned())
            .await
    }
}
