use firemage_manifest_bundle::{BundleUpload, Rendered, UploadTarget};
use firemage_wire::{
    AppliedAction, AppliedResource, ManifestApplied, ManifestBundlePlan, PlannedChange,
    PlannedPending,
};

/// The plan of a bundle: upload changes first, then each section's created or updated
/// resources; pending VMs are listed apart so a running VM's waiting change is not drift.
pub(super) fn plan(
    rendered: &Rendered,
    changes: &[AppliedAction],
    applied: &ManifestApplied,
    truncated: bool,
) -> ManifestBundlePlan {
    let mut plan = ManifestBundlePlan {
        truncated,
        ..Default::default()
    };
    for (upload, action) in rendered.uploads.iter().zip(changes) {
        if matches!(action, AppliedAction::Created | AppliedAction::Updated) {
            let (section, key) = target(upload);
            plan.differences.push(PlannedChange {
                section: section.into(),
                key: key.into(),
                action: *action,
                fields: Vec::new(),
            });
        }
    }
    for (section, entries) in sections(applied) {
        for entry in entries {
            let listed = plan
                .differences
                .iter()
                .any(|change| change.section == section && change.key == entry.key);
            match entry.action {
                AppliedAction::Created | AppliedAction::Updated if !listed => {
                    plan.differences.push(PlannedChange {
                        section: section.into(),
                        key: entry.key.clone(),
                        action: entry.action,
                        fields: entry.fields.clone(),
                    });
                }
                AppliedAction::Pending => plan.pending.push(PlannedPending {
                    section: section.into(),
                    key: entry.key.clone(),
                    fields: entry.fields.clone(),
                    reason: entry.reason.clone(),
                }),
                _ => {}
            }
        }
    }
    let mut secrets = rendered.document.secrets.clone();
    secrets.sort();
    secrets.dedup();
    plan.secrets = secrets;
    plan
}

/// Reports stored uploads in the apply result, where the document only named them.
pub(super) fn merge_uploads(
    applied: &mut ManifestApplied,
    uploads: &[BundleUpload],
    changes: &[AppliedAction],
) {
    for (upload, action) in uploads.iter().zip(changes) {
        if !matches!(action, AppliedAction::Created | AppliedAction::Updated) {
            continue;
        }
        let entries = match &upload.target {
            UploadTarget::Asset { .. } => &mut applied.assets,
            UploadTarget::Kernel { .. } => &mut applied.kernels,
        };
        let (_, key) = target(upload);
        match entries.iter_mut().find(|entry| entry.key == key) {
            Some(entry) => entry.action = *action,
            None => entries.push(AppliedResource::new(key, None, *action)),
        }
    }
}

fn target(upload: &BundleUpload) -> (&'static str, &str) {
    match &upload.target {
        UploadTarget::Asset { alias, .. } => ("assets", alias),
        UploadTarget::Kernel { name, .. } => ("kernels", name),
    }
}

/// Every section in apply order; the pattern names each one, so a new section must be added.
fn sections(applied: &ManifestApplied) -> [(&'static str, &[AppliedResource]); 12] {
    let ManifestApplied {
        secret_sources,
        server_trust,
        identity_bindings,
        service_maps,
        mounts,
        credential_providers,
        kernels,
        assets,
        networks,
        upstream_proxies,
        egress,
        vms,
    } = applied;
    [
        ("secret_sources", secret_sources),
        ("upstream_proxies", upstream_proxies),
        ("credential_providers", credential_providers),
        ("kernels", kernels),
        ("assets", assets),
        ("networks", networks),
        ("server_trust", server_trust),
        ("egress", egress),
        ("mounts", mounts),
        ("service_maps", service_maps),
        ("vms", vms),
        ("identity_bindings", identity_bindings),
    ]
}
