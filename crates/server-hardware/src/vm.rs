use axum::{
    Json,
    extract::{Path, Query, State},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{HardwareEventFilter, HardwareEventPage, HardwareUpdate, VmHardware};

pub async fn get(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<VmHardware>> {
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    Ok(Json(runtime.hardware().vm_hardware(&actor, &id).await?))
}

pub async fn update(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<HardwareUpdate>,
) -> Result<Json<VmHardware>> {
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    let status = runtime
        .hardware()
        .update_hardware(&actor, &id, input)
        .await?;
    identity.record(&runtime, "vm.hardware", &id).await?;
    Ok(Json(status))
}

pub async fn events(
    identity: Identity,
    State(runtime): State<Runtime>,
    Query(filter): Query<HardwareEventFilter>,
) -> Result<Json<HardwareEventPage>> {
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    Ok(Json(
        runtime.hardware().hardware_events(&actor, &filter).await?,
    ))
}

pub async fn vm_events(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(mut filter): Query<HardwareEventFilter>,
) -> Result<Json<HardwareEventPage>> {
    let vm = id
        .parse()
        .map_err(|_| firemage_errors::invalid!("invalid VM identifier"))?;
    firemage_server_extractors::ensure!(
        filter.vm.is_none_or(|filter| filter == vm),
        "VM filter does not match the request path"
    );
    filter.vm = Some(vm);
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    Ok(Json(
        runtime.hardware().hardware_events(&actor, &filter).await?,
    ))
}
