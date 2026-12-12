use crate::{App, error::Result, identity::Identity};
use axum::{Json, extract::State};
use firemage_wire::{HostUpdateCheck, HostUpdateInstall as Install};
use serde_json::{Value, json};

/// The latest check result behind a brief lock; `running` admits one check at a time, so
/// status and install never wait for a running check's downloads.
#[derive(Default)]
pub(crate) struct UpdateChecks {
    pub(super) running: tokio::sync::Mutex<()>,
    pub(super) latest: tokio::sync::Mutex<Option<Checked>>,
}
#[derive(Clone)]
pub(crate) struct Checked {
    id: String,
    config: firemage_config::Updater,
    manifest: firemage_update::Manifest,
    notes: Option<String>,
    checked: std::time::Instant,
    target: Option<String>,
}
pub(crate) async fn check(
    identity: Identity,
    State(app): State<App>,
    input: Option<Json<Option<HostUpdateCheck>>>,
) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let target = input
        .and_then(|Json(input)| input)
        .and_then(|input| input.version);
    if let Some(version) = &target {
        firemage_wire::ensure_release_version(version)?;
    }
    let _running = app
        .update_checks
        .running
        .try_lock()
        .map_err(|_| firemage_errors::conflict!("an update check is already running"))?;
    let config = app.management.snapshot().updater();
    firemage_errors::ensure_state!(config.enabled, "updater is disabled");
    config.validate()?;
    firemage_update::public_key(config.key())?;
    let checked = async {
        if target.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
            return Ok::<_, anyhow::Error>(None);
        }
        let client = app
            .runtime
            .updater_client(&identity.user.id, &config.outbound)
            .await?
            .with_deadline(tokio::time::Instant::now() + std::time::Duration::from_secs(30));
        let (bytes, manifest) =
            super::transfer::selected_manifest(&client, &config, target.as_deref()).await?;
        manifest.host_artifact()?;
        if !manifest.is_newer_than(env!("CARGO_PKG_VERSION"))? {
            crate::ensure!(
                target.is_none(),
                "requested version would downgrade the installed release"
            );
            return Ok::<_, anyhow::Error>(None);
        }
        let notes = super::transfer::notes(&client, &config, &manifest).await;
        Ok(Some(Checked {
            id: firemage_update::digest(&bytes),
            config,
            manifest,
            notes,
            checked: std::time::Instant::now(),
            target,
        }))
    }
    .await;
    match checked {
        Ok(checked) => {
            *app.update_checks.latest.lock().await = checked.clone();
            app.record(&identity, "updater.check", "host").await?;
            Ok(Json(view(&app, checked.as_ref()).await))
        }
        Err(error) => {
            *app.update_checks.latest.lock().await = None;
            app.record(&identity, "updater.check_failed", "host")
                .await?;
            Err(error.into())
        }
    }
}
pub(crate) async fn status(identity: Identity, State(app): State<App>) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let checked = app.update_checks.latest.lock().await.clone();
    let mut result = view(&app, checked.as_ref()).await;
    result["last_update"] = match app.updates.status(&app.runtime)? {
        Some(journal) => {
            json!({"version":journal.version,"phase":journal.phase,"message":journal.message})
        }
        None => Value::Null,
    };
    Ok(Json(result))
}
async fn view(app: &App, checked: Option<&Checked>) -> Value {
    let Some(checked) = checked else {
        return json!({"available":false,"current_version":env!("CARGO_PKG_VERSION")});
    };
    let mut blocked = app.updates.prerequisites(&app.runtime).await;
    if checked.checked.elapsed() > std::time::Duration::from_secs(600) {
        blocked.push("Check for updates again before installing.".into());
    }
    if app.management.snapshot().updater() != checked.config {
        blocked.push("Updater settings changed. Check for updates again.".into());
    }
    json!({"available":true,"release_id":checked.id,"current_version":env!("CARGO_PKG_VERSION"),"version":checked.manifest.version,"notes":checked.notes,"releases_url":checked.config.releases_url,"blocked":blocked})
}
pub(crate) async fn install(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<Install>,
) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let install = install_selected(&app, &identity, input);
    // Download and verification; the binary swap runs after the exporter has stopped.
    let result = firemage_trace_context::operation_result(
        firemage_trace_context::Operation::UpdateInstall,
        install,
    )
    .await;
    if result.is_err() {
        app.record(&identity, "updater.install_failed", "host")
            .await?;
    }
    result
}
async fn install_selected(app: &App, identity: &Identity, input: Install) -> Result<Json<Value>> {
    firemage_update::ensure_digest(&input.release_id)?;
    let checked = app
        .update_checks
        .latest
        .lock()
        .await
        .clone()
        .ok_or_else(|| firemage_errors::conflict!("check for updates before installing"))?;
    firemage_errors::ensure_state!(
        checked.id == input.release_id
            && checked.checked.elapsed() <= std::time::Duration::from_secs(600),
        "release selection expired; check for updates again"
    );
    let reservation = app.updates.begin(&app.runtime).await?;
    let _config = app.runtime.lock("server-config").await;
    firemage_errors::ensure_state!(
        app.management.snapshot().updater() == checked.config && checked.config.enabled,
        "updater settings changed; check for updates again"
    );
    let client = app
        .runtime
        .updater_client(&identity.user.id, &checked.config.outbound)
        .await?;
    let (bytes, manifest) =
        super::transfer::selected_manifest(&client, &checked.config, checked.target.as_deref())
            .await?;
    firemage_errors::ensure_state!(
        firemage_update::digest(&bytes) == checked.id
            && manifest.is_newer_than(env!("CARGO_PKG_VERSION"))?,
        "release changed; check for updates again"
    );
    let artifact = manifest.host_artifact()?;
    let url = firemage_update::artifact_url(
        &checked.config.artifact_url_template,
        &manifest.version,
        &artifact.name,
    )?;
    let staged = reservation.stage(&manifest.version)?;
    super::transfer::artifact(&client, url.as_str(), artifact, &staged).await?;
    app.record(identity, "updater.install", &manifest.version)
        .await?;
    reservation.install(staged, &manifest.version).await?;
    Ok(Json(
        json!({"status":"restarting","version":manifest.version}),
    ))
}
