use crate::{App, error::Result, identity::Identity};
use axum::{Json, extract::State};

impl App {
    pub(crate) async fn record(
        &self,
        identity: &Identity,
        action: &str,
        resource: &str,
    ) -> anyhow::Result<()> {
        // The request line carries the change at info; the resource may be a user-chosen name.
        tracing::debug!(user = %identity.user.id, action, "activity recorded");
        firemage_queries::record_activity(
            &self.runtime.db,
            &identity.user.id,
            &identity.user.username,
            action,
            resource,
        )
        .await
    }
}
pub async fn configuration(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<firemage_config::ConfigView>> {
    identity.ensure_admin()?;
    Ok(Json(app.management.view()?))
}
pub async fn validate(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<firemage_config::ConfigEdit>,
) -> Result<Json<firemage_config::ConfigView>> {
    identity.ensure_admin()?;
    let prepared = preflight(&app, &identity.user.id, &input).await?;
    Ok(Json(prepared.preview))
}
pub async fn save(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<firemage_config::ConfigEdit>,
) -> Result<Json<firemage_config::ConfigView>> {
    identity.ensure_admin()?;
    let prepared = preflight(&app, &identity.user.id, &input).await?;
    let result = save_prepared(&app, input, &prepared).await?;
    app.record(
        &identity,
        "config.save",
        &prepared.preview.changed_fields.join(","),
    )
    .await?;
    Ok(Json(result))
}
pub async fn activity(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<Vec<firemage_wire::ActivityEntry>>> {
    let actor = identity.owner_scope();
    Ok(Json(
        firemage_queries::activity_entries(&app.runtime.db, actor).await?,
    ))
}
pub async fn host(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<firemage_wire::HostSummary>> {
    let owner = identity.owner_scope();
    let mut summary = firemage_engine::summary(&app.runtime, owner).await?;
    summary.uptime_seconds = Some(app.started.elapsed().as_secs());
    Ok(Json(summary))
}

struct PreparedConfig {
    preview: firemage_config::ConfigView,
    connections: Vec<firemage_runtime::OidcConnection>,
}

// Server-config lock, database writer reservation, then file mutex. No network I/O under locks.
async fn save_prepared(
    app: &App,
    input: firemage_config::ConfigEdit,
    prepared: &PreparedConfig,
) -> anyhow::Result<firemage_config::ConfigView> {
    let _configuration = app.runtime.lock("server-config").await;
    let _fence = app
        .runtime
        .fence_oidc_connections(&prepared.connections)
        .await?;
    app.management.edit(input, true)
}

// Dependency resolution occurs without the file mutex and is fenced immediately before saving.
async fn preflight(
    app: &App,
    actor: &str,
    input: &firemage_config::ConfigEdit,
) -> anyhow::Result<PreparedConfig> {
    let before = app.management.view()?;
    let preview = app.management.edit(input.clone(), false)?;
    let old = before.server_draft()?;
    let next = preview.server_draft()?;
    let old_active: Option<firemage_config::OidcOutbound> =
        serde_json::from_value(before.effective_after_restart["oidc_outbound"].clone())?;
    let mut connections = Vec::new();
    for candidate in [
        next.oidc_outbound.as_ref(),
        serde_json::from_value::<Option<firemage_config::OidcOutbound>>(
            preview.effective_after_restart["oidc_outbound"].clone(),
        )?
        .as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if Some(candidate) != old.oidc_outbound.as_ref() && Some(candidate) != old_active.as_ref() {
            anyhow::ensure!(
                candidate
                    .owner
                    .as_deref()
                    .is_none_or(|owner| owner == actor),
                "OIDC proxy must belong to the administrator selecting it"
            );
        }
        connections.push(app.runtime.oidc_connection(candidate).await?);
    }
    let old_updater = old.updater();
    let next_updater = next.updater();
    let active_updater: firemage_config::Updater =
        serde_json::from_value(before.effective_after_restart["updater"].clone())?;
    let pending_updater: firemage_config::Updater =
        serde_json::from_value(preview.effective_after_restart["updater"].clone())?;
    for candidate in [&next_updater.outbound, &pending_updater.outbound] {
        if candidate != &old_updater.outbound && candidate != &active_updater.outbound {
            anyhow::ensure!(
                candidate
                    .owner
                    .as_deref()
                    .is_none_or(|owner| owner == actor),
                "updater proxy must belong to the administrator selecting it"
            );
        }
        connections.push(app.runtime.oidc_connection(candidate).await?);
    }
    Ok(PreparedConfig {
        preview,
        connections,
    })
}

#[cfg(test)]
#[path = "tests/managed_oidc_tests.rs"]
mod tests;
