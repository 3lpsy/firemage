use sea_orm_migration::{prelude::*, sea_orm::ConnectionTrait};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("vm_run_sequence"))
                    .col(
                        ColumnDef::new(Alias::new("vm_id"))
                            .string()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Alias::new("number")).integer().not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("vm_run_sequence"), Alias::new("vm_id"))
                            .to(Alias::new("vms"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        // Only extant VMs receive counters; removed run history cannot reconstruct older numbers.
        let source = Query::select()
            .column((Alias::new("vm_runs"), Alias::new("vm_id")))
            .expr(Func::max(Expr::col((
                Alias::new("vm_runs"),
                Alias::new("number"),
            ))))
            .from(Alias::new("vm_runs"))
            .inner_join(
                Alias::new("vms"),
                Expr::col((Alias::new("vms"), Alias::new("id")))
                    .equals((Alias::new("vm_runs"), Alias::new("vm_id"))),
            )
            .group_by_col((Alias::new("vm_runs"), Alias::new("vm_id")))
            .to_owned();
        let insert = Query::insert()
            .into_table(Alias::new("vm_run_sequence"))
            .columns([Alias::new("vm_id"), Alias::new("number")])
            .select_from(source)
            .map_err(|error| DbErr::Custom(error.to_string()))?
            .to_owned();
        let connection = manager.get_connection();
        connection
            .execute_raw(connection.get_database_backend().build(&insert))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("vm_run_sequence"))
                    .to_owned(),
            )
            .await
    }
}
