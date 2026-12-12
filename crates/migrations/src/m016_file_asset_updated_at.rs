use sea_orm_migration::{prelude::*, sea_orm::ConnectionTrait};
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("file_assets"))
                    .add_column(
                        ColumnDef::new(Alias::new("updated_at"))
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .to_owned(),
            )
            .await?;
        // Existing assets were last written when they were created.
        let db = manager.get_connection();
        db.execute_raw(
            db.get_database_backend().build(
                Query::update()
                    .table(Alias::new("file_assets"))
                    .value(
                        Alias::new("updated_at"),
                        Expr::col(Alias::new("created_at")),
                    )
                    .and_where(Expr::col(Alias::new("updated_at")).eq(0)),
            ),
        )
        .await?;
        Ok(())
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("file_assets"))
                    .drop_column(Alias::new("updated_at"))
                    .to_owned(),
            )
            .await
    }
}
