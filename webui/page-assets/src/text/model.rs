use firemage_wire::{FileAsset, LineEndings, NotEditable, TEXT_ASSET_MAX_BYTES, Vm, VmState};

/// Assets the list offers to edit: small enough and not a known binary type. The server decides.
pub fn is_text_candidate(asset: &FileAsset) -> bool {
    asset.source_kind != firemage_wire::AssetSourceKind::Git
        && asset.size_bytes <= TEXT_ASSET_MAX_BYTES
        && firemage_webui_component_code::is_likely_text(&asset.filename)
}

/// How a VM uses an asset: as its userdata script or copied to a guest path.
#[derive(Clone, Debug, PartialEq)]
pub enum Role {
    Userdata,
    Destination(String),
}

/// One reference to the asset; a VM appears once per role.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub vm_id: String,
    pub name: String,
    pub state: VmState,
    pub role: Role,
}

pub fn usages(vms: &[Vm], asset: &str) -> Vec<Usage> {
    let mut rows = Vec::new();
    for vm in vms {
        let usage = |role| Usage {
            vm_id: vm.id.clone(),
            name: vm.spec.name.clone(),
            state: vm.state,
            role,
        };
        if vm.spec.userdata_asset.as_deref() == Some(asset) {
            rows.push(usage(Role::Userdata));
        }
        for attachment in vm.spec.attachments.iter().filter(|a| a.asset_id == asset) {
            rows.push(usage(Role::Destination(attachment.destination.clone())));
        }
    }
    rows
}

/// "3 VMs (1 userdata)"; VMs count once however many roles they have.
pub fn usage_summary(rows: &[Usage]) -> String {
    let mut vms: Vec<&str> = rows.iter().map(|row| row.vm_id.as_str()).collect();
    vms.sort_unstable();
    vms.dedup();
    let userdata = rows.iter().filter(|row| row.role == Role::Userdata).count();
    let count = match vms.len() {
        0 => "No VMs".to_owned(),
        1 => "1 VM".to_owned(),
        count => format!("{count} VMs"),
    };
    if userdata == 0 {
        count
    } else {
        format!("{count} ({userdata} userdata)")
    }
}

pub fn short_sha(sha256: &str) -> &str {
    sha256.get(..12).unwrap_or(sha256)
}

/// Bytes the server stores for `content` saved with `endings`.
pub fn encoded_size(content: &str, endings: LineEndings) -> u64 {
    let crlf = match endings {
        LineEndings::Lf => 0,
        LineEndings::Crlf => content.matches('\n').count(),
    };
    (content.len() + crlf) as u64
}

pub fn not_editable_note(reason: Option<NotEditable>) -> &'static str {
    match reason {
        Some(NotEditable::TooLarge) => "Larger than 1 MiB. Text editing needs UTF-8 up to 1 MiB.",
        Some(NotEditable::MixedLineEndings) => {
            "Mixed line endings. Text editing needs one line ending style."
        }
        _ => "Binary content. Text editing needs UTF-8 up to 1 MiB.",
    }
}

pub fn state_label(state: VmState) -> &'static str {
    match state {
        VmState::Defined => "defined",
        VmState::Ready => "ready",
        VmState::Starting => "starting",
        VmState::Stopping => "stopping",
        VmState::Running => "running",
        VmState::Paused => "paused",
        VmState::Stopped => "stopped",
        VmState::Failed => "failed",
        VmState::Unknown => "unknown",
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
