use crate::{Diagnostics, MountForm, MountStatus, RetryMount};
use dioxus::prelude::*;
use firemage_mount_types::{MountDiagnostics, VmMountStatus};
use firemage_webui_component_controls::RowDisclosure;
use firemage_webui_provider_api::timestamp;

#[component]
pub(crate) fn MountRow(
    vm_id: String,
    mount: MountForm,
    name: String,
    source: String,
    conflict: String,
    view: Option<VmMountStatus>,
    fetch_error: Option<String>,
    status_unavailable: bool,
    diagnostics: Option<MountDiagnostics>,
    retry_disabled: bool,
    onchanged: EventHandler<()>,
) -> Element {
    let mut expanded = use_signal(|| false);
    let binding = view.as_ref().and_then(|view| {
        view.mounts
            .iter()
            .find(|row| row.mount_id == mount.mount_id && row.guest_path == mount.guest_path)
    });
    let label = if status_unavailable {
        "Unavailable"
    } else {
        crate::sync_label_with_activity(
            view.as_ref(),
            binding,
            diagnostics
                .as_ref()
                .and_then(|value| value.current.activity.as_ref()),
        )
    };
    let mut errors = [
        binding.and_then(|row| row.error.as_ref().map(|error| error.message.clone())),
        fetch_error.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    errors.dedup();
    let error = (!errors.is_empty()).then(|| errors.join(" "));
    let issues = fetch_error.is_some()
        || crate::is_issue_status(label)
        || binding.is_some_and(|binding| binding.error.is_some())
        || crate::is_issue_active(diagnostics.as_ref());
    let label = crate::progress_label(
        label,
        diagnostics
            .as_ref()
            .and_then(|value| value.current.activity.as_ref()),
    );
    let owner = format!(
        "{}:{}",
        if mount.uid.is_empty() {
            "default"
        } else {
            &mount.uid
        },
        if mount.gid.is_empty() {
            "default"
        } else {
            &mount.gid
        }
    );
    let initial = binding
        .map(|row| format!("{:?}", row.initial))
        .unwrap_or_else(|| "Unknown".into());
    rsx! {
        tr { class: if expanded() { "vm-row selected" } else { "vm-row" },
            td { strong { "{name}" } }
            td { class: "mono small", "{source}" }
            td { class: "mono small", "{mount.guest_path}" }
            td { class: "small", "{last_sync(binding.and_then(|row| row.completed_at_ms))}" }
            td { MountStatus { label, issues } }
            td { RowDisclosure { class: "mount-chevron", open: expanded(),
                label: "Toggle {name} details", onclick: move |_| expanded.toggle() } }
        }
        if expanded() {
            tr { class: "mount-detail-row", td { colspan: 6, div { class: "mount-details",
                dl { class: "mount-details-grid",
                    dt { "Direction" } dd { "{direction(mount.direction)}" }
                    if mount.read_only { dt { "Destination access" } dd { "Read-only" } }
                    dt { "Boot" } dd { "{crate::progress::boot_label(view.as_ref(), binding, mount.startup)}"
                        if let Some(next) = crate::progress::next_boot_label(view.as_ref(), binding, mount.startup) { div { class: "small muted", "{next}" } }
                    }
                    dt { "UID:GID" } dd { class: "mono", "{owner}" }
                    dt { "Guest permissions" } dd { class: "mono", "{mount.file_mode} / {mount.directory_mode}" }
                    dt { "Conflict winner" } dd { "{conflict}" }
                    dt { "Initial sync" } dd { "{initial}" }
                }
                Diagnostics { value: diagnostics, binding_error: error }
                RetryMount { vm_id, mount_id: mount.mount_id.clone(), binding: binding.cloned(), disabled: retry_disabled, onchanged }
            } } }
        }
    }
}
pub fn last_sync(value: Option<u64>) -> String {
    value
        .map(|at| timestamp(&serde_json::json!(at / 1000)))
        .unwrap_or_else(|| "Not completed".into())
}
pub fn direction(value: firemage_mount_types::Direction) -> &'static str {
    match value {
        firemage_mount_types::Direction::Bidirectional => "Bidirectional",
        firemage_mount_types::Direction::HostToVm => "Host to VM",
        firemage_mount_types::Direction::VmToHost => "VM to host",
    }
}
