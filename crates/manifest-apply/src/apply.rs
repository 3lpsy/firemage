use crate::{ApplyError, Mode};
use firemage_runtime::Runtime;
use firemage_wire::{ManifestApplied, ManifestDocument};

macro_rules! section {
    ($applied:ident, $name:literal, $call:expr) => {
        match $call.await {
            Ok(value) => value,
            Err(failure) => return Err(failure.into_error($name, $applied)),
        }
    };
}

/// Upserts every section in dependency order for `owner`, then starts the named VMs in
/// order. Stops at the first failure with what was applied; nothing is rolled back and a
/// re-post converges. Run `preflight` first so references fail before anything lands.
/// `rebuild` rebuilds existing VMs whose document names a different root image.
pub async fn apply(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    start: &[String],
    rebuild: bool,
) -> Result<ManifestApplied, ApplyError> {
    let applied = run(runtime, owner, document, start, rebuild, Mode::Apply);
    firemage_trace_context::operation_result(
        firemage_trace_context::Operation::ManifestApply,
        applied,
    )
    .await
}

/// `apply` without writing: every section reports the action it would take. A section that
/// cannot be compared until an earlier difference exists fails with what was planned so far.
/// `pending` names the asset and kernel uploads the caller stores before applying.
pub async fn plan(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    pending: &firemage_wire::ManifestPending,
    rebuild: bool,
) -> Result<ManifestApplied, ApplyError> {
    run(runtime, owner, document, &[], rebuild, Mode::Plan(pending)).await
}

async fn run(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    start: &[String],
    rebuild: bool,
    mode: Mode<'_>,
) -> Result<ManifestApplied, ApplyError> {
    let import = firemage_runtime::ImportOptions {
        rebuild,
        ..crate::vms::SERVER_IMPORT
    };
    let mut applied = crate::bootstrap::bootstrap(runtime, owner, document, mode).await?;
    let proxies = firemage_queries::upstream_proxies(&runtime.db, Some(owner))
        .await
        .map_err(|error| {
            crate::error::Failure::from(error).into_error("upstream_proxies", applied.clone())
        })?
        .into_iter()
        .map(|row| (row.alias, row.id))
        .collect();

    section!(
        applied,
        "kernels",
        crate::catalog::kernels(runtime, owner, document, &mut applied, mode)
    );
    section!(
        applied,
        "assets",
        crate::catalog::assets(runtime, owner, document, &mut applied, mode)
    );
    section!(
        applied,
        "networks",
        crate::network::networks(runtime, owner, document, &mut applied, mode)
    );
    section!(
        applied,
        "server_trust",
        crate::credentials::trust(runtime, owner, document, &mut applied, mode)
    );
    section!(
        applied,
        "egress",
        crate::egress::policies(runtime, owner, document, &proxies, &mut applied, mode)
    );
    section!(
        applied,
        "mounts",
        crate::mounts::apply(runtime, owner, document, &mut applied, mode)
    );
    section!(
        applied,
        "vms",
        crate::service_bindings::prepare(runtime, owner, document, &mut applied, import, mode)
    );
    section!(
        applied,
        "service_maps",
        crate::services::apply(runtime, owner, document, &mut applied, mode)
    );
    section!(
        applied,
        "vms",
        crate::vms::vms(runtime, owner, document, &mut applied, import, mode)
    );
    section!(
        applied,
        "identity_bindings",
        crate::credentials::bindings(runtime, owner, document, &mut applied, mode)
    );
    section!(
        applied,
        "start",
        crate::vms::start(runtime, owner, document, start, &mut applied)
    );
    Ok(applied)
}
