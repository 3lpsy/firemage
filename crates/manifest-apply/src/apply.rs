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
    let mut applied = ManifestApplied::default();
    section!(
        applied,
        "kernels",
        crate::catalog::kernels(runtime, document, &mut applied)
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
    let proxies = section!(
        applied,
        "upstream_proxies",
        crate::egress::proxies(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "egress",
        crate::egress::policies(runtime, owner, document, &proxies, &mut applied)
    );
    section!(
        applied,
        "vms",
        crate::vms::vms(runtime, owner, document, &mut applied)
    );
    section!(
        applied,
        "start",
        crate::vms::start(runtime, owner, document, start, &mut applied)
    );
    Ok(applied)
}
