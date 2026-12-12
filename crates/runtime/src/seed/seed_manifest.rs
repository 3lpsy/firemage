use firemage_wire::{SeedEntry, VmSpec};

/// Seed disk manifest in write order without contents; mirrors `seed_files` and is
/// checked against it in tests. Assets and secrets appear by reference only. `hardware`
/// tells whether granted hardware variables join the environment.
pub(crate) fn manifest(spec: &VmSpec, restricted: bool, hardware: bool) -> Vec<SeedEntry> {
    let entry = |path: String, destination: Option<String>, mode: u32, source: String| SeedEntry {
        path,
        destination,
        mode,
        source,
    };
    let generated = |path: &str| entry(path.into(), None, 0o600, "generated".into());
    let mut entries: Vec<SeedEntry> = spec
        .files
        .iter()
        .map(|file| {
            entry(
                file.path.clone(),
                file.destination.clone(),
                file.mode,
                "inline".into(),
            )
        })
        .collect();
    if spec.is_guest_agent_injected() {
        entries.push(entry(
            "firemage/firemage-guest".into(),
            None,
            0o755,
            "guest helper".into(),
        ));
    }
    if spec.web_terminal.is_some() {
        entries.push(generated("firemage/terminal.json"));
    }
    if !spec.mounts.is_empty() {
        entries.push(generated("firemage/mounts.json"));
        entries.push(generated("firemage/mount-workload.sh"));
        entries.push(generated("firemage/mount-audit-seconds"));
        if spec.web_terminal.is_some() {
            entries.push(generated("firemage/terminal-enabled"));
        }
    }
    if crate::guest_control::is_provisioned(spec) {
        entries.push(generated("firemage/control.json"));
        if spec.mounts.is_empty() {
            entries.push(generated("firemage/mount-workload.sh"));
            entries.push(generated("firemage/mount-audit-seconds"));
        }
        if spec.web_terminal.is_some() || !spec.mounts.is_empty() {
            entries.push(generated("firemage/control-required"));
        }
    }
    if !spec.volumes.is_empty() {
        entries.push(generated(firemage_guest_protocol::VOLUMES_FILE));
    }
    for (index, attachment) in spec.attachments.iter().enumerate() {
        entries.push(entry(
            format!("firemage/attachments/{index}-{}", attachment.asset_id),
            Some(attachment.destination.clone()),
            attachment.mode,
            format!("asset {}", attachment.asset_id),
        ));
    }
    for (index, attachment) in spec.secret_attachments.iter().enumerate() {
        entries.push(entry(
            format!("firemage/secrets/{index}"),
            Some(attachment.destination.clone()),
            attachment.mode,
            format!("secret {}", attachment.secret),
        ));
    }
    if spec.is_managed_oci()
        && !spec.is_guest_agent_injected()
        && entries.iter().any(|entry| entry.destination.is_some())
    {
        entries.push(entry(
            "firemage/firemage-guest".into(),
            None,
            0o755,
            "guest helper".into(),
        ));
    }
    if spec.is_managed_oci() {
        entries.push(generated("firemage/workload.sh"));
    }
    if spec.network.is_some() {
        entries.push(generated("firemage/network.sh"));
        if spec
            .network
            .as_ref()
            .is_some_and(|net| net.address6.is_some())
        {
            entries.push(generated("firemage/network.json"));
        }
        if restricted {
            entries.push(entry(
                "firemage/ca.pem".into(),
                None,
                0o644,
                "generated".into(),
            ));
            if spec.is_managed_oci() {
                entries.push(generated(crate::seed_trust::TRUST_SCRIPT));
            }
        }
    }
    if !spec.environment.is_empty() || (spec.network.is_some() && restricted) || hardware {
        entries.push(generated("firemage/environment.sh"));
    }
    entries
}
