use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
};
use firemage_wire::{MonitoringSpec, Vm, VmUpdateStatus};

pub async fn status(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<VmUpdateStatus>> {
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(app.runtime.update_status(&row.owner_id, &id).await?))
}

pub async fn monitoring(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(monitoring): Json<MonitoringSpec>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let vm = app
        .runtime
        .update_monitoring(&row.owner_id, &id, monitoring)
        .await?;
    app.record(&identity, "vm.update", &id).await?;
    Ok(Json(vm))
}
