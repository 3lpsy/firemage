use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use firemage_wire::{RawRequest, RawResponse, Vm, VmAction, VmSpec};
use serde::Deserialize;
use serde_json::{Value, json};

pub async fn list_vms(identity: Identity, State(app): State<App>) -> Result<Json<Vec<Vm>>> {
    Ok(Json(
        firemage_queries::vms(
            &app.runtime.db,
            if identity.user.admin {
                None
            } else {
                Some(&identity.user.id)
            },
        )
        .await?
        .into_iter()
        .map(|row| app.runtime.view_current(row))
        .collect::<anyhow::Result<_>>()?,
    ))
}
pub async fn create_vm(
    identity: Identity,
    State(app): State<App>,
    Json(spec): Json<VmSpec>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let vm = app.runtime.define(&identity.user.id, spec).await?;
    app.record(&identity, "vm.create", &vm.id).await?;
    Ok(Json(vm))
}
pub async fn get_vm(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Vm>> {
    Ok(Json(
        app.runtime
            .view_current(owned_vm(&app, &identity, &id).await?)?,
    ))
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeleteQuery {
    delete_snapshots: bool,
}
pub async fn delete_vm(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let owner = owned_vm(&app, &identity, &id).await?.owner_id;
    app.runtime
        .delete_with_snapshots(&owner, &id, query.delete_snapshots)
        .await?;
    app.record(&identity, "vm.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn action(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(action): Json<VmAction>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let owner = owned_vm(&app, &identity, &id).await?.owner_id;
    let label = action.label();
    // Rebuild saves the spec, so it honors If-Match like a VM update.
    let vm = match action {
        VmAction::Rebuild { rootfs } => {
            let revision = crate::if_match::expected_revision(&headers, "VM's spec_revision")?;
            app.runtime
                .rebuild_vm(&owner, &id, rootfs, revision.as_deref())
                .await?
        }
        action => app.runtime.action(&owner, &id, action).await?,
    };
    app.record(&identity, &format!("vm.{label}"), &id).await?;
    Ok(Json(vm))
}
pub async fn raw(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<RawRequest>,
) -> Result<Json<RawResponse>> {
    identity.ensure_admin()?;
    let owner = owned_vm(&app, &identity, &id).await?.owner_id;
    let is_mutation = input.method != "GET";
    let response = app.runtime.firecracker_request(&owner, &id, input).await?;
    if is_mutation {
        app.record(&identity, "vm.firecracker", &id).await?;
    }
    Ok(Json(response))
}
#[derive(Deserialize)]
pub struct FileQuery {
    path: String,
    run: Option<String>,
}
pub async fn output(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(query): Query<FileQuery>,
) -> Result<Json<Value>> {
    let owner = owned_vm(&app, &identity, &id).await?.owner_id;
    let bytes = app
        .runtime
        .output(
            &owner,
            &id,
            &query.path,
            crate::runs::run_param(&query.run)?,
        )
        .await?;
    use base64::Engine;
    Ok(Json(
        json!({"path":query.path,"base64":base64::engine::general_purpose::STANDARD.encode(bytes)}),
    ))
}
pub async fn update_vm(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(spec): Json<VmSpec>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let owner = owned_vm(&app, &identity, &id).await?.owner_id;
    let revision = crate::if_match::expected_revision(&headers, "VM's spec_revision")?;
    let vm = app
        .runtime
        .update_if_match(&owner, &id, spec, revision.as_deref())
        .await?;
    app.record(&identity, "vm.update", &id).await?;
    Ok(Json(vm))
}
pub(crate) async fn owned_vm(
    app: &App,
    identity: &Identity,
    id: &str,
) -> anyhow::Result<firemage_orm::vms::Model> {
    if identity.user.admin {
        firemage_queries::vm_by_id(&app.runtime.db, id).await
    } else {
        firemage_queries::vm(&app.runtime.db, &identity.user.id, id).await
    }
}
