use super::{Snapshot, fingerprints};
use anyhow::{Context, ensure};

// This proof is limited to the empty interface created by the held start transaction.
pub(crate) fn empty_tap(
    snapshot: &Snapshot,
    tap: &str,
    index: Option<u32>,
    uid: Option<u32>,
) -> anyhow::Result<u32> {
    let link = snapshot
        .link(tap)
        .context("unlabelled created TAP disappeared")?;
    ensure!(
        index.is_none_or(|index| index == link.index)
            && link.tag.is_none()
            && link.raw["ifalias"].as_str().unwrap_or_default().is_empty()
            && link.raw["linkinfo"]["info_kind"] == "tun"
            && link.raw["linkinfo"]["info_data"]["type"] == "tap",
        "unlabelled TAP identity changed; retain it for operator inspection"
    );
    ensure!(
        !link.raw["flags"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|flag| flag == "UP")),
        "unlabelled TAP is unexpectedly up"
    );
    if let Some(uid) = uid {
        ensure!(
            fingerprints::numeric(&link.raw["linkinfo"]["info_data"]["user"]) == Some(uid),
            "unlabelled TAP owner differs"
        );
    }
    ensure!(
        !snapshot
            .addresses
            .iter()
            .any(|row| row["ifindex"].as_u64() == Some(link.index as u64)
                && row["addr_info"]
                    .as_array()
                    .is_some_and(|addresses| !addresses.is_empty())),
        "unlabelled TAP has addresses"
    );
    ensure!(
        !snapshot
            .routes
            .iter()
            .flatten()
            .any(|row| fingerprints::is_referencing_device(row, tap)),
        "unlabelled TAP has routes"
    );
    ensure!(
        !snapshot
            .nft_objects
            .iter()
            .any(|object| super::legacy_proof::is_string_present(object, tap)),
        "unlabelled TAP has firewall references"
    );
    Ok(link.index)
}
