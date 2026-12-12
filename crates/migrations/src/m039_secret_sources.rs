use sea_orm_migration::{prelude::*, sea_orm::ConnectionTrait};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in [
            ColumnDef::new(Alias::new("source")).text().to_owned(),
            ColumnDef::new(Alias::new("revision"))
                .big_integer()
                .not_null()
                .default(1)
                .to_owned(),
            ColumnDef::new(Alias::new("incarnation"))
                .text()
                .not_null()
                .default("")
                .to_owned(),
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new("secrets"))
                        .add_column(column)
                        .to_owned(),
                )
                .await?;
        }
        let db = manager.get_connection();
        db.execute_raw(
            db.get_database_backend().build(
                Query::update()
                    .table(Alias::new("secrets"))
                    .value(
                        Alias::new("incarnation"),
                        Expr::cust("lower(hex(randomblob(16)))"),
                    )
                    .and_where(Expr::col(Alias::new("incarnation")).eq("")),
            ),
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in ["source", "revision", "incarnation"] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new("secrets"))
                        .drop_column(Alias::new(column))
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
