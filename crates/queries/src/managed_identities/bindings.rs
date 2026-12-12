use firemage_orm::{managed_binding_sets as sets, managed_identity_bindings as bindings, vms};
use firemage_wire::IdentityBindingsUpdate;
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub async fn identity_bindings(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
) -> anyhow::Result<(u64, Vec<bindings::Model>)> {
    ensure_vm_owner(db, owner, vm).await?;
    let revision = sets::Entity::find_by_id(vm)
        .filter(sets::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .map_or(0, |row| row.revision);
    let rows = bindings::Entity::find()
        .filter(bindings::Column::OwnerId.eq(owner))
        .filter(bindings::Column::VmId.eq(vm))
        .order_by_asc(bindings::Column::Alias)
        .all(db)
        .await?;
    Ok((u64::try_from(revision)?, rows))
}
pub async fn identity_uses(
    db: &impl ConnectionTrait,
    owner: &str,
    identity: &str,
) -> anyhow::Result<Vec<bindings::Model>> {
    super::managed_identity(db, owner, identity).await?;
    Ok(bindings::Entity::find()
        .filter(bindings::Column::OwnerId.eq(owner))
        .filter(bindings::Column::IdentityId.eq(identity))
        .order_by_asc(bindings::Column::VmId)
        .all(db)
        .await?)
}
pub async fn replace_identity_bindings(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
    input: &IdentityBindingsUpdate,
) -> anyhow::Result<()> {
    replace_identity_bindings_with_events(db, owner, vm, input, &[]).await
}

pub async fn replace_identity_bindings_with_events(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
    input: &IdentityBindingsUpdate,
    events: &[firemage_wire::IdentityEvent],
) -> anyhow::Result<()> {
    anyhow::ensure!(
        events.len() <= 64,
        "too many credential binding audit events"
    );
    firemage_errors::ensure_valid!(
        input.bindings.len() <= 32,
        "a VM can have at most 32 credential bindings"
    );
    let revision = i64::try_from(input.revision)?;
    firemage_errors::ensure_valid!(revision < i64::MAX, "invalid bindings revision");
    let tx = db.begin().await?;
    ensure_vm_owner(&tx, owner, vm).await?;
    let mut aliases = std::collections::BTreeSet::new();
    for binding in &input.bindings {
        binding.validate()?;
        firemage_errors::ensure_valid!(
            aliases.insert(binding.alias.as_str()),
            "duplicate credential routing alias"
        );
        let identity = super::managed_identity(&tx, owner, &binding.identity_id).await?;
        firemage_errors::ensure_valid!(
            identity.purpose == binding.purpose.as_str(),
            "credential purpose does not match its binding"
        );
        if let Some(ssh) = &binding.ssh {
            let trust = super::server_trust(&tx, owner, &ssh.trust_id).await?;
            let trust: firemage_wire::ServerTrust = serde_json::from_str(&trust.spec)?;
            firemage_errors::ensure_valid!(
                matches!(
                    trust.configuration,
                    firemage_wire::TrustConfiguration::Ssh { .. }
                ),
                "SSH bindings require SSH server trust"
            );
        }
    }
    if revision == 0 {
        if sets::Entity::find_by_id(vm).one(&tx).await?.is_some() {
            return Err(crate::CatalogRevisionConflict.into());
        }
        sets::ActiveModel {
            vm_id: Set(vm.into()),
            owner_id: Set(owner.into()),
            revision: Set(1),
        }
        .insert(&tx)
        .await?;
    } else {
        let changed = sets::Entity::update_many()
            .col_expr(sets::Column::Revision, Expr::value(revision + 1))
            .filter(sets::Column::VmId.eq(vm))
            .filter(sets::Column::OwnerId.eq(owner))
            .filter(sets::Column::Revision.eq(revision))
            .exec(&tx)
            .await?;
        if changed.rows_affected != 1 {
            return Err(crate::CatalogRevisionConflict.into());
        }
    }
    let previous = bindings::Entity::find()
        .filter(bindings::Column::OwnerId.eq(owner))
        .filter(bindings::Column::VmId.eq(vm))
        .all(&tx)
        .await?;
    bindings::Entity::delete_many()
        .filter(bindings::Column::OwnerId.eq(owner))
        .filter(bindings::Column::VmId.eq(vm))
        .exec(&tx)
        .await?;
    for binding in &input.bindings {
        let spec = serde_json::to_string(binding)?;
        let id = previous
            .iter()
            .find(|row| row.alias == binding.alias && row.spec == spec)
            .map(|row| row.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        bindings::ActiveModel {
            id: Set(id),
            owner_id: Set(owner.into()),
            vm_id: Set(vm.into()),
            identity_id: Set(binding.identity_id.clone()),
            alias: Set(binding.alias.clone()),
            revision: Set(revision + 1),
            spec: Set(spec),
        }
        .insert(&tx)
        .await?;
    }
    let enabled: Vec<_> = input
        .bindings
        .iter()
        .filter(|binding| binding.enabled)
        .map(|binding| binding.identity_id.clone())
        .collect();
    crate::credential_restrictions::retain_credential_unlocks(&tx, owner, vm, &enabled).await?;
    for event in events {
        super::events::record_identity_event_in(&tx, owner, event).await?;
    }
    tx.commit().await?;
    Ok(())
}
pub async fn delete_vm_identity_bindings(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
) -> anyhow::Result<()> {
    ensure_vm_owner(db, owner, vm).await?;
    bindings::Entity::delete_many()
        .filter(bindings::Column::OwnerId.eq(owner))
        .filter(bindings::Column::VmId.eq(vm))
        .exec(db)
        .await?;
    crate::credential_restrictions::retain_credential_unlocks(db, owner, vm, &[]).await?;
    Ok(())
}
async fn ensure_vm_owner(db: &impl ConnectionTrait, owner: &str, vm: &str) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm)?;
    firemage_errors::ensure_valid!(
        vms::Entity::find_by_id(vm)
            .filter(vms::Column::OwnerId.eq(owner))
            .one(db)
            .await?
            .is_some(),
        "VM not found"
    );
    Ok(())
}
