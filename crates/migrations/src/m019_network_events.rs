use sea_orm_migration::prelude::*;

/// Network monitoring rows. Integer key: a run may hold hundreds of thousands of rows.
/// No FK to vms/vm_runs (like vm_runs): the runtime cascades deletes explicitly.
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let table = || Alias::new("network_events");
        let text = |name: &str| ColumnDef::new(Alias::new(name)).text().to_owned();
        let int = |name: &str| ColumnDef::new(Alias::new(name)).integer().to_owned();
        let big = |name: &str| ColumnDef::new(Alias::new(name)).big_integer().to_owned();
        manager
            .create_table(
                Table::create()
                    .table(table())
                    .col(
                        ColumnDef::new(Alias::new("id"))
                            .big_integer()
                            .not_null()
                            .auto_increment()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Alias::new("owner_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("vm_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("run_id")).string())
                    .col(big("at").not_null())
                    .col(ColumnDef::new(Alias::new("kind")).string().not_null())
                    .col(text("proto"))
                    .col(text("src_ip"))
                    .col(int("src_port"))
                    .col(text("dst_ip"))
                    .col(int("dst_port"))
                    .col(text("host"))
                    .col(text("method"))
                    .col(text("path"))
                    .col(int("status"))
                    .col(text("rule"))
                    .col(ColumnDef::new(Alias::new("verdict")).string().not_null())
                    .col(text("reason"))
                    .col(big("bytes_in").not_null().default(0))
                    .col(big("bytes_out").not_null().default(0))
                    .col(big("duration_ms"))
                    .col(text("headers"))
                    .col(text("detail"))
                    .foreign_key(
                        ForeignKey::create()
                            .from(table(), Alias::new("owner_id"))
                            .to(Alias::new("users"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("network_events_scope")
                    .table(table())
                    .col(Alias::new("owner_id"))
                    .col(Alias::new("vm_id"))
                    .col(Alias::new("run_id"))
                    .col(Alias::new("id"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("network_events_vm_at")
                    .table(table())
                    .col(Alias::new("vm_id"))
                    .col(Alias::new("at"))
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Alias::new("network_events")).to_owned())
            .await
    }
}
