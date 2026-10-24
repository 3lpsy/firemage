use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{
    AssignEgressPolicy, CatalogEgressPolicy, EgressPolicyInput, EgressPolicyUpdate, Vm,
};

pub async fn list(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<Vec<CatalogEgressPolicy>>> {
    Ok(Json(
        app.runtime.catalog_policies(identity.owner_scope()).await?,
    ))
}
pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<CatalogEgressPolicy>> {
    Ok(Json(
        app.runtime
            .catalog_policy(identity.owner_scope(), &id)
            .await?,
    ))
}
pub async fn create(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<EgressPolicyInput>,
) -> Result<Json<CatalogEgressPolicy>> {
    identity.ensure_admin()?;
    let row = app
        .runtime
        .create_egress_policy(&identity.user.id, input)
        .await?;
    app.record(&identity, "egress.policy.create", &row.id)
        .await?;
    Ok(Json(app.runtime.policy_view(row).await?))
}
pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<EgressPolicyUpdate>,
) -> Result<Json<CatalogEgressPolicy>> {
    identity.ensure_admin()?;
    let row = app.runtime.policy_row(identity.owner_scope(), &id).await?;
    let row = app
        .runtime
        .update_egress_policy(&row.owner_id, &id, input)
        .await?;
    app.record(&identity, "egress.policy.update", &id).await?;
    Ok(Json(app.runtime.policy_view(row).await?))
}
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let row = app.runtime.policy_row(identity.owner_scope(), &id).await?;
    app.runtime.delete_egress_policy(&row.owner_id, &id).await?;
    app.record(&identity, "egress.policy.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn assign(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<AssignEgressPolicy>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let result = app
        .runtime
        .assign_egress_policy_input(&row.owner_id, &id, input.policy_ids)
        .await?;
    app.record(&identity, "vm.egress.policy", &id).await?;
    Ok(Json(result))
}
