use firemage_orm::hardware_usb_leases as leases;
use firemage_wire::{HardwareAccess, HardwareGrants};
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub struct NewUsbLease<'a> {
    pub id: uuid::Uuid,
    pub physical_key: &'a str,
    pub owner: &'a str,
    pub vm: &'a str,
    pub grant: uuid::Uuid,
    pub device: uuid::Uuid,
    pub run: Option<&'a str>,
    pub generation: u64,
    pub record: &'a serde_json::Value,
}

pub async fn usb_leases(db: &impl ConnectionTrait) -> anyhow::Result<Vec<leases::Model>> {
    Ok(leases::Entity::find()
        .order_by_asc(leases::Column::Id)
        .all(db)
        .await?)
}

/// Host takeover follows this durable reservation; current grant and owner are checked atomically.
pub async fn insert_usb_lease(
    db: &DatabaseConnection,
    input: NewUsbLease<'_>,
) -> anyhow::Result<leases::Model> {
    firemage_wire::ensure_asset_id(input.owner)?;
    firemage_wire::ensure_asset_id(input.vm)?;
    anyhow::ensure!(
        !input.id.is_nil() && !input.grant.is_nil() && !input.device.is_nil(),
        "invalid USB lease identity"
    );
    let generation = i64::try_from(input.generation)?;
    anyhow::ensure!(
        generation > 0
            && input.physical_key.len() <= 128
            && !input.physical_key.is_empty()
            && input
                .physical_key
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || b":.-".contains(&byte)),
        "invalid USB lease generation or physical key"
    );
    ensure_record(input.record)?;
    let transaction = db.begin().await?;
    let binding = super::vm_hardware(&transaction, input.owner, input.vm)
        .await?
        .ok_or(crate::NotFound("VM hardware"))?;
    let desired: HardwareGrants = serde_json::from_str(&binding.desired)?;
    firemage_errors::ensure_state!(
        desired.grants.iter().any(|grant| grant.id == input.grant
            && grant.device == input.device
            && grant.access == HardwareAccess::RawUsb),
        "raw USB grant was revoked"
    );
    if let Some(run) = input.run {
        firemage_wire::ensure_asset_id(run)?;
        let current = crate::active_run(&transaction, input.owner, input.vm).await?;
        firemage_errors::ensure_state!(
            current.is_some_and(|current| current.id == run),
            "USB VM run changed"
        );
    }
    let result = leases::ActiveModel {
        id: Set(input.id.to_string()),
        physical_key: Set(input.physical_key.into()),
        owner_id: Set(input.owner.into()),
        vm_id: Set(input.vm.into()),
        grant_id: Set(input.grant.to_string()),
        device_id: Set(input.device.to_string()),
        run_id: Set(input.run.map(str::to_owned)),
        generation: Set(generation),
        record: Set(input.record.to_string()),
        stage: Set("pending".into()),
        error: Set(None),
        updated_at_ms: Set(crate::now() * 1000),
    }
    .insert(&transaction)
    .await?;
    transaction.commit().await?;
    Ok(result)
}

pub async fn update_usb_lease(
    db: &impl ConnectionTrait,
    id: uuid::Uuid,
    generation: u64,
    record: &serde_json::Value,
    expected_stage: &str,
    stage: &str,
    error: Option<&str>,
) -> anyhow::Result<()> {
    ensure_record(record)?;
    anyhow::ensure!(
        matches!(
            (expected_stage, stage),
            (
                "pending",
                "pending" | "attached" | "revoked" | "recovery-pending"
            ) | ("attached", "attached" | "revoked" | "recovery-pending")
                | ("revoked", "revoked" | "recovery-pending")
                | ("recovery-pending", "recovery-pending" | "revoked")
        ),
        "invalid USB lease stage transition"
    );
    anyhow::ensure!(
        error.is_none_or(|error| error.len() <= 1024 && !error.chars().any(char::is_control)),
        "invalid USB lease diagnostic"
    );
    let changed = leases::Entity::update_many()
        .col_expr(leases::Column::Record, Expr::value(record.to_string()))
        .col_expr(leases::Column::Stage, Expr::value(stage))
        .col_expr(leases::Column::Error, Expr::value(error))
        .col_expr(
            leases::Column::UpdatedAtMs,
            Expr::value(crate::now() * 1000),
        )
        .filter(leases::Column::Id.eq(id.to_string()))
        .filter(leases::Column::Generation.eq(i64::try_from(generation)?))
        .filter(leases::Column::Stage.eq(expected_stage))
        .exec(db)
        .await?;
    firemage_errors::ensure_state!(changed.rows_affected == 1, "USB lease generation changed");
    Ok(())
}

pub async fn delete_usb_lease(
    db: &impl ConnectionTrait,
    id: uuid::Uuid,
    generation: u64,
) -> anyhow::Result<()> {
    let changed = leases::Entity::delete_many()
        .filter(leases::Column::Id.eq(id.to_string()))
        .filter(leases::Column::Generation.eq(i64::try_from(generation)?))
        .filter(leases::Column::Stage.eq("revoked"))
        .exec(db)
        .await?;
    firemage_errors::ensure_state!(changed.rows_affected == 1, "USB lease generation changed");
    Ok(())
}

fn ensure_record(record: &serde_json::Value) -> anyhow::Result<()> {
    anyhow::ensure!(
        record.is_object() && record.to_string().len() <= 64 * 1024,
        "invalid USB recovery record"
    );
    Ok(())
}
