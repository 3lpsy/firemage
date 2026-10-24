use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Alias::new("credential_restrictions"))
                    .col(ColumnDef::new(Alias::new("owner_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("vm_id")).string().not_null())
                    .col(
                        ColumnDef::new(Alias::new("identity_id"))
                            .string()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(Alias::new("process_start"))
                            .string()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("unlock_token")).string())
                    .col(ColumnDef::new(Alias::new("expires_at_ns")).big_integer())
                    .primary_key(
                        Index::create()
                            .col(Alias::new("vm_id"))
                            .col(Alias::new("identity_id")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(
                                Alias::new("credential_restrictions"),
                                Alias::new("owner_id"),
                            )
                            .to(Alias::new("users"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(Alias::new("credential_restrictions"), Alias::new("vm_id"))
                            .to(Alias::new("vms"), Alias::new("id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(
                                Alias::new("credential_restrictions"),
                                Alias::new("identity_id"),
                            )
                            .to(Alias::new("managed_identities"), Alias::new("id"))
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
                    .table(Alias::new("credential_restrictions"))
                    .to_owned(),
            )
            .await
    }
}
