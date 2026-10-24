use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use firemage_wire::{Vm, VmConfigExport, VmConfigImport, VmConfigPreview};

pub async fn export(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<VmConfigExport>> {
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(VmConfigExport {
        toml: app
            .runtime
            .export_vm_config(&row.owner_id, &id, false)
            .await?,
    }))
}
pub async fn preview(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<VmConfigImport>,
) -> Result<Json<VmConfigPreview>> {
    identity.ensure_admin()?;
    Ok(Json(
        app.runtime
            .resolve_vm_config(&identity.user.id, &input, None)
            .await?
            .1,
    ))
}
pub async fn import(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<VmConfigImport>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let vm = app
        .runtime
        .import_vm_config(&identity.user.id, &input, None)
        .await?;
    app.record(&identity, "vm.import", &vm.id).await?;
    Ok(Json(vm))
}
pub async fn preview_existing(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<VmConfigImport>,
) -> Result<Json<VmConfigPreview>> {
    identity.ensure_admin()?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(
        app.runtime
            .resolve_vm_config(&row.owner_id, &input, Some(&id))
            .await?
            .1,
    ))
}
pub async fn import_existing(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<VmConfigImport>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let revision = crate::if_match::expected_revision(&headers, "VM's spec_revision")?;
    let vm = app
        .runtime
        .import_vm_config_if_match(&row.owner_id, &input, Some(&id), revision.as_deref())
        .await?;
    app.record(&identity, "vm.import-config", &id).await?;
    Ok(Json(vm))
}
