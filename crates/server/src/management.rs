use crate::{App, error::Result, identity::Identity};
use axum::{Json, extract::State};

impl App {
    pub(crate) async fn record(
        &self,
        identity: &Identity,
        action: &str,
        resource: &str,
    ) -> anyhow::Result<()> {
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
    Ok(Json(app.management.edit(input, false)?))
}
pub async fn save(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<firemage_config::ConfigEdit>,
) -> Result<Json<firemage_config::ConfigView>> {
    identity.ensure_admin()?;
    let result = app.management.edit(input, true)?;
    app.record(&identity, "config.save", "server").await?;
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
