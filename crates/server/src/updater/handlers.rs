use crate::{App, error::Result, identity::Identity};
use axum::{Json, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone)]
pub(crate) struct Checked {
    id: String,
    config: firemage_config::Updater,
    manifest: firemage_update::Manifest,
    notes: Option<String>,
    checked: std::time::Instant,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Install {
    release_id: String,
}

pub(crate) async fn check(identity: Identity, State(app): State<App>) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let mut cache = app
        .update_checks
        .try_lock()
        .map_err(|_| anyhow::anyhow!("an update check is already running"))?;
    let config = app.management.snapshot().updater();
    crate::ensure!(config.enabled, "updater is disabled");
    config.validate()?;
    firemage_update::public_key(config.key())?;
    let client = app
        .runtime
        .updater_client(&identity.user.id, &config.outbound)
        .await?
        .with_deadline(tokio::time::Instant::now() + std::time::Duration::from_secs(30));
    let checked = async {
        let (bytes, manifest) = super::transfer::manifest(&client, &config).await?;
        manifest.host_artifact()?;
        if !manifest.is_newer_than(env!("CARGO_PKG_VERSION"))? {
            return Ok::<_, anyhow::Error>(None);
        }
        let notes = super::transfer::notes(&client, &config, &manifest).await;
        Ok(Some(Checked {
            id: firemage_update::digest(&bytes),
            config,
            manifest,
            notes,
            checked: std::time::Instant::now(),
        }))
    }
    .await;
    match checked {
        Ok(checked) => {
            *cache = checked;
            app.record(&identity, "updater.check", "host").await?;
            Ok(Json(view(&app, cache.as_ref()).await))
        }
        Err(error) => {
            *cache = None;
            app.record(&identity, "updater.check_failed", "host")
                .await?;
            Err(error.into())
        }
    }
}
pub(crate) async fn status(identity: Identity, State(app): State<App>) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let checked = app.update_checks.lock().await.clone();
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
    let result = install_selected(&app, &identity, input).await;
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
        .lock()
        .await
        .clone()
        .ok_or_else(|| anyhow::anyhow!("check for updates before installing"))?;
    crate::ensure!(
        checked.id == input.release_id
            && checked.checked.elapsed() <= std::time::Duration::from_secs(600),
        "release selection expired; check for updates again"
    );
    let reservation = app.updates.begin(&app.runtime).await?;
    let _config = app.runtime.lock("server-config").await;
    crate::ensure!(
        app.management.snapshot().updater() == checked.config && checked.config.enabled,
        "updater settings changed; check for updates again"
    );
    let client = app
        .runtime
        .updater_client(&identity.user.id, &checked.config.outbound)
        .await?;
    let (bytes, manifest) = super::transfer::manifest(&client, &checked.config).await?;
    crate::ensure!(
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
