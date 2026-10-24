use firemage_orm::{network_capture_totals as totals, vm_runs, vms};
use firemage_wire::{NetworkSummary, RuleCounter};
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set, sea_query::OnConflict};

#[derive(Default)]
pub struct CaptureTotals {
    pub recorded: bool,
    pub allowed_bytes: u64,
    pub denied_bytes: u64,
    pub denied_packets: u64,
    pub rule_counters: Vec<RuleCounter>,
}
impl CaptureTotals {
    pub fn merge_into(self, summary: &mut NetworkSummary) {
        summary.allowed_bytes = summary.allowed_bytes.max(self.allowed_bytes);
        summary.denied_bytes = summary.denied_bytes.max(self.denied_bytes);
        summary.denied_packets = summary.denied_packets.max(self.denied_packets);
        summary.rule_counters = self.rule_counters;
    }
}
fn validate(owner: &str, vm: &str, run: Option<&str>) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm)?;
    if let Some(run) = run {
        firemage_wire::ensure_asset_id(run)?;
    }
    Ok(())
}
pub async fn capture_totals(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
    run: Option<&str>,
) -> anyhow::Result<CaptureTotals> {
    validate(owner, vm, run)?;
    let row = totals::Entity::find_by_id((vm.to_owned(), run.unwrap_or_default().to_owned()))
        .filter(totals::Column::OwnerId.eq(owner))
        .one(db)
        .await?;
    match row {
        None => Ok(CaptureTotals::default()),
        Some(row) => Ok(CaptureTotals {
            recorded: true,
            allowed_bytes: row.allowed_bytes.max(0) as u64,
            denied_bytes: row.denied_bytes.max(0) as u64,
            denied_packets: row.denied_packets.max(0) as u64,
            rule_counters: serde_json::from_str(&row.rule_counters)?,
        }),
    }
}
/// Replace the cumulative checkpoint, so retries do not count an interval twice.
pub async fn save_capture_totals(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
    run: Option<&str>,
    value: CaptureTotals,
) -> anyhow::Result<()> {
    validate(owner, vm, run)?;
    anyhow::ensure!(
        vms::Entity::find_by_id(vm)
            .filter(vms::Column::OwnerId.eq(owner))
            .one(db)
            .await?
            .is_some(),
        crate::NotFound("VM")
    );
    if let Some(run) = run {
        anyhow::ensure!(
            vm_runs::Entity::find_by_id(run)
                .filter(vm_runs::Column::OwnerId.eq(owner))
                .filter(vm_runs::Column::VmId.eq(vm))
                .one(db)
                .await?
                .is_some(),
            crate::NotFound("run")
        );
    }
    let integer = |value| i64::try_from(value).unwrap_or(i64::MAX);
    totals::Entity::insert(totals::ActiveModel {
        vm_id: Set(vm.to_owned()),
        scope: Set(run.unwrap_or_default().to_owned()),
        owner_id: Set(owner.to_owned()),
        allowed_bytes: Set(integer(value.allowed_bytes)),
        denied_bytes: Set(integer(value.denied_bytes)),
        denied_packets: Set(integer(value.denied_packets)),
        rule_counters: Set(serde_json::to_string(&value.rule_counters)?),
    })
    .on_conflict(
        OnConflict::columns([totals::Column::VmId, totals::Column::Scope])
            .update_columns([
                totals::Column::AllowedBytes,
                totals::Column::DeniedBytes,
                totals::Column::DeniedPackets,
                totals::Column::RuleCounters,
            ])
            .to_owned(),
    )
    .exec(db)
    .await?;
    Ok(())
}
pub async fn delete_capture_totals(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
    run: Option<&str>,
) -> anyhow::Result<()> {
    validate(owner, vm, run)?;
    let mut delete = totals::Entity::delete_many()
        .filter(totals::Column::OwnerId.eq(owner))
        .filter(totals::Column::VmId.eq(vm));
    if let Some(run) = run {
        delete = delete.filter(totals::Column::Scope.eq(run));
    }
    delete.exec(db).await?;
    Ok(())
}
