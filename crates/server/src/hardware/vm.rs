use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use firemage_wire::{HardwareEventFilter, HardwareEventPage, HardwareUpdate, VmHardware};

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<VmHardware>> {
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    Ok(Json(app.runtime.vm_hardware(&actor, &id).await?))
}

pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<HardwareUpdate>,
) -> Result<Json<VmHardware>> {
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    let status = app.runtime.update_hardware(&actor, &id, input).await?;
    app.record(&identity, "vm.hardware", &id).await?;
    Ok(Json(status))
}

pub async fn events(
    identity: Identity,
    State(app): State<App>,
    Query(filter): Query<HardwareEventFilter>,
) -> Result<Json<HardwareEventPage>> {
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    Ok(Json(app.runtime.hardware_events(&actor, &filter).await?))
}

pub async fn vm_events(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(mut filter): Query<HardwareEventFilter>,
) -> Result<Json<HardwareEventPage>> {
    let vm = id
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid VM identifier"))?;
    crate::ensure!(
        filter.vm.is_none_or(|filter| filter == vm),
        "VM filter does not match the request path"
    );
    filter.vm = Some(vm);
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    Ok(Json(app.runtime.hardware_events(&actor, &filter).await?))
}
