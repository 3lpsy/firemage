use crate::{
    App,
    error::Error,
    identity::Identity,
    manifest::{ManifestApplyError, record},
};
use axum::{Json, extract::State};
use firemage_manifest_bundle::Rendered;
use firemage_wire::{AppliedAction, ManifestApplied, ManifestBundle, ManifestBundlePlan};

mod uploads;
mod view;

/// `POST /v1/manifests/bundle/plan` (administrator): renders the bundle and reports what
/// apply would change, writing nothing.
pub async fn plan(
    identity: Identity,
    State(app): State<App>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<ManifestBundlePlan>, Error> {
    identity.ensure_admin()?;
    let input = decode(body)?;
    let owner = identity.user.id.as_str();
    let rendered = render(input.clone()).await?;
    let changes = uploads::changes(&app, owner, &rendered.uploads).await?;
    let pending = uploads::pending(&rendered.uploads, &changes);
    firemage_manifest_apply::preflight_pending(&app.runtime, owner, &rendered.document, &pending)
        .await?;
    let document = &rendered.document;
    let planned =
        firemage_manifest_apply::plan(&app.runtime, owner, document, &pending, input.rebuild).await;
    match planned {
        Ok(applied) => Ok(Json(view::plan(&rendered, &changes, &applied, false))),
        Err(error) => {
            let partial = view::plan(&rendered, &changes, &error.applied, true);
            // A later section may need an id only an earlier creation yields; otherwise it fails.
            if partial
                .differences
                .iter()
                .any(|change| change.action == AppliedAction::Created)
            {
                Ok(Json(partial))
            } else {
                let at = error.failed.map(|at| format!("{} {}", at.section, at.key));
                Err(match at {
                    Some(at) => error.source.context(at).into(),
                    None => error.source.into(),
                })
            }
        }
    }
}

/// `POST /v1/manifests/bundle/apply` (administrator): renders the bundle, stores changed
/// uploads after a clean preflight, then applies the document with nothing started.
pub async fn apply(
    identity: Identity,
    State(app): State<App>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<ManifestApplied>, ManifestApplyError> {
    identity.ensure_admin()?;
    let input = decode(body)?;
    let rendered = render(input.clone()).await?;
    // A started apply finishes and records its activity even if the client disconnects.
    firemage_runtime_host::spawn_operation(converge(app, identity, rendered, input.rebuild))
        .await
        .map_err(anyhow::Error::from)?
        .map(Json)
}

async fn converge(
    app: App,
    identity: Identity,
    rendered: Rendered,
    rebuild: bool,
) -> Result<ManifestApplied, ManifestApplyError> {
    let owner = identity.user.id.as_str();
    let _apply = app.runtime.lock(&format!("manifest-apply:{owner}")).await;
    let changes = uploads::changes(&app, owner, &rendered.uploads).await?;
    firemage_manifest_apply::preflight_pending(
        &app.runtime,
        owner,
        &rendered.document,
        &uploads::pending(&rendered.uploads, &changes),
    )
    .await?;
    uploads::store(&app, owner, &rendered.uploads, &changes).await?;
    let result =
        firemage_manifest_apply::apply(&app.runtime, owner, &rendered.document, &[], rebuild).await;
    let mut applied = match result {
        Ok(applied) => applied,
        Err(mut error) => {
            view::merge_uploads(&mut error.applied, &rendered.uploads, &changes);
            record(&app, &identity, &error.applied, &[]).await;
            return Err(error.into());
        }
    };
    view::merge_uploads(&mut applied, &rendered.uploads, &changes);
    record(&app, &identity, &applied, &[]).await;
    Ok(applied)
}

/// Bundle files travel as base64, 4/3 of their bytes, with up to 1 MiB of JSON around them.
pub(crate) fn body_limit() -> axum::extract::DefaultBodyLimit {
    let encoded = firemage_wire::BUNDLE_MAX_BYTES.div_ceil(3) * 4;
    axum::extract::DefaultBodyLimit::max(encoded + 1024 * 1024)
}

/// The body decoded after the admin gate, so an unknown key is a plain 400.
fn decode(body: serde_json::Value) -> anyhow::Result<ManifestBundle> {
    let input: ManifestBundle = serde_json::from_value(body)
        .map_err(|error| firemage_errors::invalid!("invalid manifest bundle: {error}"))?;
    input.validate()?;
    Ok(input)
}

async fn render(bundle: ManifestBundle) -> anyhow::Result<Rendered> {
    tokio::task::spawn_blocking(move || firemage_manifest_bundle::render(&bundle)).await?
}
