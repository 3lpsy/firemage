use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Browser sessions slide with activity up to this deadline; existing rows keep a fixed expiry.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("credentials"))
                    .add_column(ColumnDef::new(Alias::new("renewable_until")).big_integer())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("credentials"))
                    .drop_column(Alias::new("renewable_until"))
                    .to_owned(),
            )
            .await
    }
}
