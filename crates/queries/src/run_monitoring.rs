use firemage_orm::{vm_runs, vms};
use firemage_wire::{MonitoringSpec, RunOverrides};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QuerySelect, Set,
    TransactionTrait,
};

/// Freeze the best pre-upgrade value before the first mutable VM-default edit is admitted.
pub async fn backfill_run_monitoring(db: &crate::DatabaseConnection) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    loop {
        let rows = vm_runs::Entity::find()
            .filter(vm_runs::Column::EffectiveMonitoring.is_null())
            .limit(500)
            .all(&tx)
            .await?;
        if rows.is_empty() {
            break;
        }
        for run in rows {
            let vm = vms::Entity::find_by_id(&run.vm_id)
                .filter(vms::Column::OwnerId.eq(&run.owner_id))
                .one(&tx)
                .await?
                .ok_or(crate::NotFound("VM"))?;
            let monitoring = resolve_run_monitoring(&vm.spec, run.overrides.as_deref())?;
            let mut active: vm_runs::ActiveModel = run.into();
            active.effective_monitoring = Set(Some(serde_json::to_string(&monitoring)?));
            active.update(&tx).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

pub(crate) fn resolve_run_monitoring(
    spec: &str,
    overrides: Option<&str>,
) -> anyhow::Result<MonitoringSpec> {
    let monitoring = monitoring_from_spec(spec)?;
    let overrides: Option<RunOverrides> = overrides.map(serde_json::from_str).transpose()?;
    Ok(overrides
        .and_then(|overrides| overrides.monitoring)
        .unwrap_or(monitoring))
}

/// Historical reads never consult a mutable VM default once a run exists.
pub fn run_monitoring(run: &vm_runs::Model) -> anyhow::Result<MonitoringSpec> {
    serde_json::from_str(
        run.effective_monitoring
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("run monitoring upgrade is incomplete"))?,
    )
    .map_err(Into::into)
}

/// Called inside the VM-spec transaction; immutable start overrides remain unchanged.
pub async fn set_active_run_monitoring(
    db: &impl ConnectionTrait,
    owner: &str,
    vm_id: &str,
    monitoring: &MonitoringSpec,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    anyhow::ensure!(
        vms::Entity::find_by_id(vm_id)
            .filter(vms::Column::OwnerId.eq(owner))
            .one(db)
            .await?
            .is_some(),
        crate::NotFound("VM")
    );
    let unconverted = vm_runs::Entity::find()
        .filter(vm_runs::Column::VmId.eq(vm_id))
        .filter(vm_runs::Column::OwnerId.eq(owner))
        .filter(vm_runs::Column::EffectiveMonitoring.is_null())
        .one(db)
        .await?;
    anyhow::ensure!(
        unconverted.is_none(),
        "run monitoring upgrade is incomplete"
    );
    vm_runs::Entity::update_many()
        .col_expr(
            vm_runs::Column::EffectiveMonitoring,
            sea_orm::sea_query::Expr::value(serde_json::to_string(monitoring)?),
        )
        .filter(vm_runs::Column::OwnerId.eq(owner))
        .filter(vm_runs::Column::VmId.eq(vm_id))
        .filter(vm_runs::Column::State.is_not_in(["stopped", "failed"]))
        .exec(db)
        .await?;
    Ok(())
}

pub(crate) fn monitoring_from_spec(spec: &str) -> anyhow::Result<MonitoringSpec> {
    #[derive(serde::Deserialize)]
    struct Fields {
        #[serde(default)]
        monitoring: MonitoringSpec,
    }
    Ok(serde_json::from_str::<Fields>(spec)?.monitoring)
}
