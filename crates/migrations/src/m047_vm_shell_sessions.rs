use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Named shell sessions added to a VM outside its definition; names are unique per VM.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let table = Alias::new("vm_shell_sessions");
        manager
            .create_table(
                Table::create()
                    .table(table.clone())
                    .col(ColumnDef::new(Alias::new("vm_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("name")).text().not_null())
                    .col(ColumnDef::new(Alias::new("owner_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("command")).text().not_null())
                    .col(ColumnDef::new(Alias::new("user")).text())
                    .col(ColumnDef::new(Alias::new("cwd")).text())
                    .col(
                        ColumnDef::new(Alias::new("created_at_ms"))
                            .big_integer()
                            .not_null(),
                    )
                    .primary_key(
                        Index::create()
                            .col(Alias::new("vm_id"))
                            .col(Alias::new("name")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(table.clone(), Alias::new("vm_id"))
                            .to(Alias::new("vms"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(table, Alias::new("owner_id"))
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
                    .table(Alias::new("vm_shell_sessions"))
                    .to_owned(),
            )
            .await
    }
}
