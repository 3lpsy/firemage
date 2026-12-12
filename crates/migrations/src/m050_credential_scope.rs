use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// What a credential may call, and when it was created so an API token can rotate to its own
/// lifetime; every existing session and token keeps full access and has no creation time.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("credentials"))
                    .add_column(
                        ColumnDef::new(Alias::new("scope"))
                            .string()
                            .not_null()
                            .default("full"),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("credentials"))
                    .add_column(ColumnDef::new(Alias::new("created_at")).big_integer())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("credentials"))
                    .drop_column(Alias::new("created_at"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("credentials"))
                    .drop_column(Alias::new("scope"))
                    .to_owned(),
            )
            .await
    }
}
