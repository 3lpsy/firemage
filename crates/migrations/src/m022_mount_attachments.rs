use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("mount_attachments"))
                    .col(
                        ColumnDef::new(Alias::new("id"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Alias::new("mount_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("vm_id")).text().not_null())
                    .col(ColumnDef::new(Alias::new("guest_path")).text().not_null())
                    .col(ColumnDef::new(Alias::new("direction")).text().not_null())
                    .index(
                        Index::create()
                            .name("mount_attachments_vm_id_mount_id")
                            .unique()
                            .col(Alias::new("vm_id"))
                            .col(Alias::new("mount_id")),
                    )
                    .index(
                        Index::create()
                            .name("mount_attachments_vm_id_guest_path")
                            .unique()
                            .col(Alias::new("vm_id"))
                            .col(Alias::new("guest_path")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("mount_attachments"), Alias::new("mount_id"))
                            .to(Alias::new("mounts"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("mount_attachments"), Alias::new("vm_id"))
                            .to(Alias::new("vms"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(Alias::new("mount_attachments"))
                    .to_owned(),
            )
            .await
    }
}
