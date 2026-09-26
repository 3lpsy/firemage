use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("vm_runs"))
                    .col(
                        ColumnDef::new(Alias::new("id"))
                            .string()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Alias::new("vm_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("owner_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("number")).integer().not_null())
                    .col(ColumnDef::new(Alias::new("state")).string().not_null())
                    .col(ColumnDef::new(Alias::new("exit_code")).integer())
                    .col(ColumnDef::new(Alias::new("error")).text())
                    .col(
                        ColumnDef::new(Alias::new("started_at"))
                            .big_integer()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("finished_at")).big_integer())
                    .col(ColumnDef::new(Alias::new("overrides")).text())
                    .col(
                        ColumnDef::new(Alias::new("disk_bytes"))
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .index(
                        Index::create()
                            .name("vm_runs_vm_number")
                            .unique()
                            .col(Alias::new("vm_id"))
                            .col(Alias::new("number")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("vm_runs"), Alias::new("owner_id"))
                            .to(Alias::new("users"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("vm_runs_owner_vm")
                    .table(Alias::new("vm_runs"))
                    .col(Alias::new("owner_id"))
                    .col(Alias::new("vm_id"))
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Alias::new("vm_runs")).to_owned())
            .await
    }
}
