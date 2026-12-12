use firemage_orm::{hardware_devices, vm_hardware as binding, vms};
use firemage_wire::{HardwareEndpoints, HardwareGrants, HardwareIdentity, HardwareUpdate};
use sea_orm::{ConnectionTrait, Set, TransactionTrait, prelude::*};

pub(crate) async fn is_current_owner(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
) -> anyhow::Result<bool> {
    Ok(vms::Entity::find_by_id(vm)
        .filter(vms::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .is_some())
}

async fn ensure_vm(db: &impl ConnectionTrait, owner: &str, vm: &str) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm)?;
    if !is_current_owner(db, owner, vm).await? {
        return Err(crate::NotFound("VM").into());
    }
    Ok(())
}

pub async fn vm_hardware(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
) -> anyhow::Result<Option<binding::Model>> {
    ensure_vm(db, owner, vm).await?;
    Ok(binding::Entity::find_by_id(vm)
        .filter(binding::Column::OwnerId.eq(owner))
        .one(db)
        .await?)
}

/// Persist reservations before publishing endpoints; empty grants retain this row.
pub async fn update_vm_hardware(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
    input: &HardwareUpdate,
    endpoints: &HardwareEndpoints,
    is_admin: bool,
) -> anyhow::Result<binding::Model> {
    input.desired.ensure_valid()?;
    endpoints.ensure_valid()?;
    let revision = i64::try_from(input.revision)?;
    firemage_errors::ensure_valid!(
        (0..i64::MAX).contains(&revision),
        "invalid hardware revision"
    );
    let tx = db.begin().await?;
    ensure_vm(&tx, owner, vm).await?;
    let previous = binding::Entity::find_by_id(vm).one(&tx).await?;
    if let Some(row) = &previous {
        firemage_errors::ensure_state!(
            row.owner_id == owner,
            "hardware grants require reconciliation after an ownership change"
        );
        if row.revision != revision {
            return Err(crate::CatalogRevisionConflict.into());
        }
        endpoints.ensure_retains(&serde_json::from_str(&row.endpoints)?)?;
    } else if revision != 0 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    let old: HardwareGrants = previous
        .as_ref()
        .map(|row| serde_json::from_str(&row.desired))
        .transpose()?
        .unwrap_or_default();
    if !is_admin {
        input.desired.ensure_withdrawal_from(&old)?;
    }
    for grant in &input.desired.grants {
        let device = hardware_devices::Entity::find_by_id(grant.device.to_string())
            .one(&tx)
            .await?
            .ok_or(crate::NotFound("hardware device"))?;
        let identity: HardwareIdentity = serde_json::from_str(&device.identity)?;
        firemage_errors::ensure_valid!(
            identity.method() == grant.access.method(),
            "hardware access profile does not match device"
        );
        anyhow::ensure!(
            !grant.access.is_network_service() || endpoints.port(identity.method()).is_some(),
            "hardware grant has no endpoint reservation"
        );
    }
    let generation = previous.as_ref().map_or(Ok(1), |row| {
        row.generation
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("hardware generation exhausted"))
    })?;
    let mut active = previous
        .clone()
        .map(Into::into)
        .unwrap_or_else(|| binding::ActiveModel {
            vm_id: Set(vm.into()),
            owner_id: Set(owner.into()),
            usbmuxd_id_high_water: Set(0),
            ..Default::default()
        });
    active.desired = Set(serde_json::to_string(&input.desired)?);
    active.endpoints = Set(serde_json::to_string(endpoints)?);
    active.revision = Set(revision + 1);
    active.generation = Set(generation);
    active.pending = Set(true);
    active.error = Set(None);
    active.updated_at_ms = Set(crate::now() * 1000);
    let row = if previous.is_some() {
        active.update(&tx).await?
    } else {
        active.insert(&tx).await?
    };
    tx.commit().await?;
    Ok(row)
}

pub async fn allocate_usbmuxd_ids(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
    count: u32,
) -> anyhow::Result<std::ops::RangeInclusive<u32>> {
    anyhow::ensure!(
        count > 0 && count <= 16,
        "invalid usbmuxd identity allocation"
    );
    let tx = db.begin().await?;
    let row = vm_hardware(&tx, owner, vm)
        .await?
        .ok_or(crate::NotFound("VM hardware"))?;
    let old = u32::try_from(row.usbmuxd_id_high_water)?;
    let next = old
        .checked_add(count)
        .ok_or_else(|| anyhow::anyhow!("usbmuxd device identifiers exhausted"))?;
    let result = binding::Entity::update_many()
        .col_expr(
            binding::Column::UsbmuxdIdHighWater,
            Expr::value(i64::from(next)),
        )
        .filter(binding::Column::VmId.eq(vm))
        .filter(binding::Column::OwnerId.eq(owner))
        .filter(binding::Column::UsbmuxdIdHighWater.eq(i64::from(old)))
        .exec(&tx)
        .await?;
    firemage_errors::ensure_state!(
        result.rows_affected == 1,
        "usbmuxd identity allocation changed"
    );
    tx.commit().await?;
    Ok(old + 1..=next)
}

pub async fn finish_hardware_update(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
    generation: i64,
    error: Option<&str>,
) -> anyhow::Result<()> {
    ensure_vm(db, owner, vm).await?;
    anyhow::ensure!(
        error.is_none_or(|s| s.len() <= 256 && !s.chars().any(char::is_control)),
        "invalid hardware status"
    );
    let changed = binding::Entity::update_many()
        .col_expr(binding::Column::Pending, Expr::value(error.is_some()))
        .col_expr(binding::Column::Error, Expr::value(error))
        .filter(binding::Column::VmId.eq(vm))
        .filter(binding::Column::OwnerId.eq(owner))
        .filter(binding::Column::Generation.eq(generation))
        .exec(db)
        .await?;
    firemage_errors::ensure_state!(changed.rows_affected == 1, "hardware authorization changed");
    Ok(())
}
