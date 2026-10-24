use crate::ApplyError;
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
pub async fn apply(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    start: &[String],
) -> Result<ManifestApplied, ApplyError> {
    let mut applied = crate::apply_credential_bootstrap(runtime, owner, document).await?;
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
        crate::catalog::kernels(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "assets",
        crate::catalog::assets(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "networks",
        crate::network::networks(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "server_trust",
        crate::credentials::trust(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "egress",
        crate::egress::policies(runtime, owner, document, &proxies, &mut applied)
    );
    section!(
        applied,
        "mounts",
        crate::mounts::apply(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "vms",
        crate::service_bindings::prepare(
            runtime,
            owner,
            document,
            &mut applied,
            crate::vms::SERVER_IMPORT
        )
    );
    section!(
        applied,
        "service_maps",
        crate::services::apply(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "vms",
        crate::vms::vms(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "identity_bindings",
        crate::credentials::bindings(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "start",
        crate::vms::start(runtime, owner, document, start, &mut applied)
    );
    Ok(applied)
}
