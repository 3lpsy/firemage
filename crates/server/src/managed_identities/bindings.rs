use super::payload::SensitiveJson;
use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
};
use firemage_wire::*;

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<VmIdentityBindings>> {
    ensure_identity_id(&id)?;
    Ok(Json(
        app.runtime
            .vm_identity_bindings(&identity.user.id, &id)
            .await?,
    ))
}

pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<IdentityBindingsUpdate>,
) -> Result<Json<VmIdentityBindings>> {
    ensure_identity_id(&id)?;
    crate::ensure!(
        input.bindings.len() <= 32,
        "a VM can have at most 32 credential bindings"
    );
    for binding in &input.bindings {
        binding.validate()?;
    }
    let result = app
        .runtime
        .set_vm_identity_bindings(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "vm.identities", &id).await?;
    Ok(Json(result))
}
