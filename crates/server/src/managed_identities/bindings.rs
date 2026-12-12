use super::payload::SensitiveJson;
use crate::{
    App,
    error::{Error, Result},
    identity::Identity,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::*;

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<VmIdentityBindings>> {
    ensure_credential_owner(&app, &identity, &id).await?;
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
    ensure_credential_owner(&app, &identity, &id).await?;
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

/// Credential access stays with the VM's owner. A VM the caller cannot see is 404; an
/// administrator who sees another owner's VM is told why instead.
async fn ensure_credential_owner(app: &App, identity: &Identity, id: &str) -> Result<()> {
    ensure_identity_id(id)?;
    let row = crate::resources::owned_vm(app, identity, id).await?;
    if row.owner_id != identity.user.id {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "credential access for this VM is managed by its owner".into(),
        ));
    }
    Ok(())
}
