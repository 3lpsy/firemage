use crate::{App, error::Error, identity::Identity};
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use firemage_wire::{
    AppliedAction, AppliedResource, FailedResource, ManifestApplied, ManifestApply,
    ManifestApplyFailure, ManifestPreflight,
};

/// The API error shape plus what was applied before the failure; boxed to keep the
/// handler's error variant small.
pub struct ManifestApplyError(StatusCode, Box<ManifestApplyFailure>);
impl From<Error> for ManifestApplyError {
    fn from(Error(status, error): Error) -> Self {
        Self(
            status,
            Box::new(ManifestApplyFailure {
                error,
                applied: ManifestApplied::default(),
                failed: None,
            }),
        )
    }
}
impl From<anyhow::Error> for ManifestApplyError {
    fn from(error: anyhow::Error) -> Self {
        Error::from(error).into()
    }
}
impl From<firemage_manifest_apply::ApplyError> for ManifestApplyError {
    fn from(error: firemage_manifest_apply::ApplyError) -> Self {
        let Error(status, message) = Error::from(error.source);
        Self(
            status,
            Box::new(ManifestApplyFailure {
                error: message,
                applied: *error.applied,
                failed: error.failed,
            }),
        )
    }
}
impl IntoResponse for ManifestApplyError {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

/// `POST /v1/manifests/apply` (administrator): validates, preflights every reference in the
/// caller's library, applies in dependency order and starts the named VMs. The body is
/// decoded after the admin gate so unknown keys (a `file` reference) are a plain 400.
pub async fn apply(
    identity: Identity,
    State(app): State<App>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<ManifestApplied>, ManifestApplyError> {
    identity.ensure_admin()?;
    let input: ManifestApply = serde_json::from_value(body)
        .map_err(|error| firemage_errors::invalid!("invalid manifest: {error}"))?;
    input.validate()?;
    input.document.validate(false)?;
    let owner = identity.user.id.as_str();
    let start = input.start_names();
    // VMs are matched by name before import, so overlapping applies would each create one.
    let _apply = app.runtime.lock(&format!("manifest-apply:{owner}")).await;
    firemage_manifest_apply::preflight(&app.runtime, owner, &input.document).await?;
    let started = std::time::Instant::now();
    let result =
        firemage_manifest_apply::apply(&app.runtime, owner, &input.document, &start, input.rebuild)
            .await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok(_) => tracing::info!(user = owner, elapsed_ms, "manifest applied"),
        Err(error) => tracing::warn!(
            user = owner,
            section = error.failed.as_ref().map(|at| at.section.as_str()),
            error = %format_args!("{:#}", error.source),
            "manifest apply failed"
        ),
    }
    // The outcome is settled here; activity is best-effort because VMs may already run.
    let (applied, started) = match &result {
        Ok(applied) => (applied, start.as_slice()),
        Err(error) => (
            error.applied.as_ref(),
            started_before(&start, error.failed.as_ref()),
        ),
    };
    record(&app, &identity, applied, started).await;
    Ok(Json(result?))
}

/// `POST /v1/manifests/preflight` (administrator): apply's checks with the secrets and uploads
/// the client writes afterwards counted as present, so a bad reference fails before any write.
pub async fn preflight(
    identity: Identity,
    State(app): State<App>,
    Json(body): Json<serde_json::Value>,
) -> Result<StatusCode, Error> {
    identity.ensure_admin()?;
    let input: ManifestPreflight = serde_json::from_value(body)
        .map_err(|error| firemage_errors::invalid!("invalid manifest: {error}"))?;
    input.document.validate(false)?;
    input.validate()?;
    let owner = identity.user.id.as_str();
    firemage_manifest_apply::preflight_pending(
        &app.runtime,
        owner,
        &input.document,
        &input.pending,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The start names that ran before a failure at `failed`; none unless it was a start.
fn started_before<'a>(start: &'a [String], failed: Option<&FailedResource>) -> &'a [String] {
    match failed {
        Some(at) if at.section == "start" => {
            &start[..start.iter().position(|name| name == &at.key).unwrap_or(0)]
        }
        _ => &[],
    }
}

/// Activity for what landed, with the labels the single-resource routes write. A failed
/// insert is logged and never changes the response.
pub(crate) async fn record(
    app: &App,
    identity: &Identity,
    applied: &ManifestApplied,
    started: &[String],
) {
    let mut entries = vec![("manifest.apply", identity.user.id.as_str())];
    entries.extend(entries_for(applied));
    for name in started {
        if let Some(id) = applied
            .vms
            .iter()
            .find(|entry| &entry.key == name)
            .and_then(|entry| entry.id.as_deref())
        {
            entries.push(("vm.start", id));
        }
    }
    for (label, resource) in entries {
        if let Err(error) = app.record(identity, label, resource).await {
            // VM activity also belongs in that VM's log.
            let vm = label.starts_with("vm.").then_some(resource);
            tracing::warn!(vm, label, resource, "activity not recorded: {error:#}");
        }
    }
}

/// A create or update row per changed resource, in apply order. The pattern names every
/// section, so a new one fails to compile until it is given its labels here.
fn entries_for(applied: &ManifestApplied) -> Vec<(&'static str, &str)> {
    let ManifestApplied {
        secret_sources,
        server_trust,
        identity_bindings,
        service_maps,
        mounts,
        credential_providers,
        kernels,
        assets,
        networks,
        upstream_proxies,
        egress,
        vms,
    } = applied;
    let sections: [(&[AppliedResource], &'static str, &'static str, bool); 12] = [
        (secret_sources, "secret.source", "secret.source", false),
        (
            server_trust,
            "credential.trust.create",
            "credential.trust.update",
            true,
        ),
        (
            identity_bindings,
            "credential.bindings.update",
            "credential.bindings.update",
            true,
        ),
        (
            service_maps,
            "service-map.create",
            "service-map.update",
            true,
        ),
        (mounts, "mount.create", "mount.update", true),
        (
            credential_providers,
            "credential-provider.create",
            "credential-provider.update",
            true,
        ),
        (kernels, "kernel.import", "kernel.alias", false),
        (assets, "asset.import", "asset.replace", true),
        (networks, "network.create", "network.update", false),
        (
            upstream_proxies,
            "egress.proxy.create",
            "egress.proxy.update",
            true,
        ),
        (egress, "egress.policy.create", "egress.policy.update", true),
        (vms, "vm.import", "vm.import-config", true),
    ];
    let mut entries = Vec::new();
    for (resources, created, updated, by_id) in sections {
        for entry in resources {
            let label = match entry.action {
                AppliedAction::Created => created,
                AppliedAction::Updated => updated,
                AppliedAction::Unchanged | AppliedAction::Pending => continue,
            };
            let resource = match (&entry.id, by_id) {
                (Some(id), true) => id.as_str(),
                _ => entry.key.as_str(),
            };
            entries.push((label, resource));
        }
    }
    entries
}

#[cfg(test)]
mod tests;
