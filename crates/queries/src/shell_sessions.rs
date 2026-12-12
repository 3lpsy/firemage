use anyhow::Context;
use firemage_orm::vm_shell_sessions as sessions;
use firemage_wire::ShellSessionDefinition;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, Set,
};

/// The sessions added to one VM, by name. Callers authorize the VM; rows also match the owner.
pub async fn added_shell_sessions(
    db: &impl ConnectionTrait,
    owner: &str,
    vm_id: &str,
) -> anyhow::Result<Vec<ShellSessionDefinition>> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    let rows = sessions::Entity::find()
        .filter(sessions::Column::OwnerId.eq(owner))
        .filter(sessions::Column::VmId.eq(vm_id))
        .order_by_asc(sessions::Column::Name)
        .all(db)
        .await?;
    rows.into_iter().map(definition).collect()
}

/// Stores a validated session; the primary key refuses a second row of the same name.
pub async fn insert_shell_session(
    db: &impl ConnectionTrait,
    owner: &str,
    vm_id: &str,
    session: &ShellSessionDefinition,
    created_at_ms: i64,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    session.validate()?;
    sessions::ActiveModel {
        vm_id: Set(vm_id.into()),
        name: Set(session.name.clone()),
        owner_id: Set(owner.into()),
        command: Set(serde_json::to_string(&session.command)?),
        user: Set(session.user.clone()),
        cwd: Set(session.cwd.clone()),
        created_at_ms: Set(created_at_ms),
    }
    .insert(db)
    .await?;
    Ok(())
}

/// Whether a row of that name existed and is now gone.
pub async fn delete_shell_session(
    db: &impl ConnectionTrait,
    owner: &str,
    vm_id: &str,
    name: &str,
) -> anyhow::Result<bool> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    let deleted = sessions::Entity::delete_many()
        .filter(sessions::Column::OwnerId.eq(owner))
        .filter(sessions::Column::VmId.eq(vm_id))
        .filter(sessions::Column::Name.eq(name))
        .exec(db)
        .await?;
    Ok(deleted.rows_affected == 1)
}

pub async fn delete_vm_shell_sessions(
    db: &impl ConnectionTrait,
    owner: &str,
    vm_id: &str,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    sessions::Entity::delete_many()
        .filter(sessions::Column::OwnerId.eq(owner))
        .filter(sessions::Column::VmId.eq(vm_id))
        .exec(db)
        .await?;
    Ok(())
}

// A stored row was validated on insert; one that no longer parses is an error, not skipped.
fn definition(row: sessions::Model) -> anyhow::Result<ShellSessionDefinition> {
    let command = serde_json::from_str(&row.command)
        .with_context(|| format!("stored session {} has an invalid command", row.name))?;
    Ok(ShellSessionDefinition {
        name: row.name,
        command,
        user: row.user,
        cwd: row.cwd,
    })
}

#[cfg(test)]
mod tests;
