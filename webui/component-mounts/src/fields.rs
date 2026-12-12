use crate::MountForm;
use dioxus::prelude::*;
use firemage_mount_types::{ConflictPolicy, Direction, MountSource, MountStartup};
use firemage_webui_component_controls::{Icon, Notice};
use firemage_webui_provider_api::get;
use firemage_wire::CatalogMount;

#[component]
pub fn MountFields(
    mut value: Signal<Vec<MountForm>>,
    mut managed_init: Signal<bool>,
    #[props(default)] custom_image: bool,
    #[props(default)] init_disabled: bool,
    #[props(default)] data_disabled: bool,
    #[props(default)] read_only_locked: bool,
) -> Element {
    let mut catalog = use_resource(|| async {
        serde_json::from_value::<Vec<CatalogMount>>(get("/v1/mounts").await?)
            .map_err(|error| error.to_string())
    });
    let rows = catalog
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    rsx! {
        section { class: "vm-attachments",
            div { class: "heading compact", h3 { "Synchronized mounts" }
                button { r#type: "button", class: "icon-button", "aria-label": "Refresh mounts", title: "Refresh mounts", onclick: move |_| catalog.restart(), Icon { name: "refresh", size: 16 } }
            }
            p { class: "small muted", "Files sync in the background unless you choose to wait before boot. Other VMs may share these mounts." }
            match catalog.read().as_ref() {
                Some(Err(error)) => rsx! { Notice { message: error.clone() } },
                None => rsx! { p { "Loading mounts…" } },
                _ => rsx! {},
            }
            for index in 0..value.read().len() {
                div { class: "attachment-row",
                    div { class: "attachment-fields",
                        div { class: "field", label { r#for: "mount-choice-{index}", "Mount" }
                            firemage_webui_component_controls::ResourceSelect {
                                id: "mount-choice-{index}", disabled: data_disabled || (read_only_locked && value.read()[index].read_only && value.read()[index].direction == Direction::HostToVm), value: value.read()[index].mount_id.clone(),
                                placeholder: "Choose a mount", required: true,
                                options: rows.iter().map(|row| (row.id.clone(), format!("{} · {}", row.definition.name, source_kind(&row.definition.source)))).collect(),
                                onchange: move |id| value.write()[index].mount_id = id,
                            }
                        }
                        if let Some(row)=rows.iter().find(|row|row.id==value.read()[index].mount_id) {
                            if let MountSource::S3 { connection,.. }=&row.definition.source {
                                firemage_webui_component_controls::ConnectionDetails {value:connection.clone()}
                                p {class:"small muted", Link {to:format!("/mounts/{}",row.id),"Edit catalog source connection"}}
                            }
                        }
                        label { class: "field", r#for: "mount-path-{index}", span { "Guest directory" }
                            input { id: "mount-path-{index}", disabled: data_disabled || (read_only_locked && value.read()[index].read_only && value.read()[index].direction == Direction::HostToVm), required: true, placeholder: "/workspace", value: "{value.read()[index].guest_path}", oninput: move |event|value.write()[index].guest_path = event.value() }
                        }
                        div { class: "field",
                            div { class: "destination-field-label",
                                label { r#for: "mount-direction-{index}", "Direction" }
                                button { r#type: "button", disabled: data_disabled || (read_only_locked && value.read()[index].read_only && value.read()[index].direction == Direction::HostToVm), class: "icon-button danger subtle", "aria-label": "Detach mount {index + 1}", title: "Detach mount", onclick: move |_|{value.write().remove(index);}, Icon { name: "close" } }
                            }
                            select { id: "mount-direction-{index}", disabled: data_disabled || (read_only_locked && value.read()[index].read_only && value.read()[index].direction == Direction::HostToVm), value: direction_value(value.read()[index].direction), onchange: move |event| {
                                let direction = match event.value().as_str() { "host-to-vm" => Direction::HostToVm, "vm-to-host"=>Direction::VmToHost, _=>Direction::Bidirectional };
                                let mut rows = value.write();
                                rows[index].direction = direction;
                                if direction == Direction::Bidirectional { rows[index].read_only = false; }
                            },
                                option { value: "bidirectional", selected: value.read()[index].direction == Direction::Bidirectional, "Bidirectional" } option { value: "host-to-vm", disabled: read_only_locked && value.read()[index].read_only, selected: value.read()[index].direction == Direction::HostToVm, "Host to VM" } option { value: "vm-to-host", selected: value.read()[index].direction == Direction::VmToHost, "VM to host" }
                            }
                        }
                    }
                    if value.read()[index].direction != Direction::Bidirectional {
                        label { class: "check",
                            input { id: "mount-read-only-{index}", r#type: "checkbox", disabled: data_disabled || read_only_locked,
                                checked: value.read()[index].read_only,
                                onchange: move |event| value.write()[index].read_only = event.checked()
                            }
                            "Read-only destination"
                        }
                        p { class: "small muted",
                            if value.read()[index].direction == Direction::HostToVm {
                                "Read-only denies guest writes. Stop the VM before changing read-only guest mounts."
                            } else {
                                "Guest changes overwrite host edits. Host permissions stay writable; host edits never sync into the guest."
                            }
                        }
                    }
                    label { class: "check",
                        input { id: "mount-startup-{index}", r#type: "checkbox", checked: value.read()[index].startup == MountStartup::Blocking,
                            onchange: move |event| value.write()[index].startup = if event.checked() { MountStartup::Blocking } else { MountStartup::Background }
                        }
                        "Wait for initial sync before userdata and workload start"
                    }
                    p { class: "small muted", "Startup choice applies on the next boot. Background directories can contain partial or retained files." }
                    details { open: true, summary { "Guest permissions" }
                        div { class: "file-ownership-fields",
                            label { class: "field", r#for: "mount-uid-{index}", span { "User ID" } input { id: "mount-uid-{index}", disabled: data_disabled, r#type: "number", min: "0", placeholder: "Default", value: "{value.read()[index].uid}", oninput: move |event|value.write()[index].uid = event.value() } }
                            label { class: "field", r#for: "mount-gid-{index}", span { "Group ID" } input { id: "mount-gid-{index}", disabled: data_disabled, r#type: "number", min: "0", placeholder: "Default", value: "{value.read()[index].gid}", oninput: move |event|value.write()[index].gid = event.value() } }
                            label { class: "field", r#for: "mount-file-mode-{index}", span { "File mode (octal)" } input { id: "mount-file-mode-{index}", disabled: data_disabled, value: "{value.read()[index].file_mode}", oninput: move |event|value.write()[index].file_mode = event.value() } }
                            label { class: "field", r#for: "mount-directory-mode-{index}", span { "Directory mode (octal)" } input { id: "mount-directory-mode-{index}", disabled: data_disabled, value: "{value.read()[index].directory_mode}", oninput: move |event|value.write()[index].directory_mode = event.value() } }
                        }
                        label { class: "field", r#for: "mount-xattrs-{index}", span { "Extended attributes (one user.* name per line)" }
                            textarea { id: "mount-xattrs-{index}", disabled: data_disabled, rows: 3, value: "{value.read()[index].xattrs}", oninput: move |event|value.write()[index].xattrs = event.value() }
                        }
                    }
                    if let Some(row) = rows.iter().find(|row|row.id == value.read()[index].mount_id) {
                        dl { class: "key-values", dt { "Conflict winner" } dd { if row.definition.conflict_policy == ConflictPolicy::HostWins { "Host" } else { "VM" } }
                            dt { "Source" } dd { class: "mono small", "{source_label(&row.definition.source)}" }
                            dt { "Shared with" } dd { "{row.attachments.len()} VM attachments" }
                        }
                    }
                }
            }
            if value.read().is_empty() { p { class: "small muted", "No mounts attached." } }
            button { r#type: "button", disabled: data_disabled || value.read().len() >= 32, onclick: move |_|value.write().push(MountForm::default()), "+ Attach mount" }
            p { class: "small muted", "Conflict policy and host permissions belong to the shared mount. Detaching leaves files on both sides." }
            if custom_image && !value.read().is_empty() {
                label { class: "check", input { r#type: "checkbox", checked: managed_init(), disabled: init_disabled, onchange: move |event| managed_init.set(event.checked()) } "This image implements the managed mount startup contract." }
                p { class: "small muted", "Custom images must wait for mount readiness and support workload freezing. Configure the guest init before starting this VM." }
            }
        }
    }
}
pub(crate) fn direction_value(direction: Direction) -> &'static str {
    match direction {
        Direction::Bidirectional => "bidirectional",
        Direction::HostToVm => "host-to-vm",
        Direction::VmToHost => "vm-to-host",
    }
}
pub(crate) fn source_kind(source: &MountSource) -> &'static str {
    match source {
        MountSource::Local { .. } => "Server directory",
        MountSource::Remote { .. } => "CLI directory",
        MountSource::S3 {
            backend: firemage_mount_types::S3Backend::Aws,
            ..
        } => "AWS S3",
        MountSource::S3 { .. } => "Garage",
    }
}
pub(crate) fn source_label(source: &MountSource) -> String {
    match source {
        MountSource::Local { path } => path.clone(),
        MountSource::Remote { endpoint_id } => endpoint_id.clone(),
        MountSource::S3 { bucket, prefix, .. } => format!("s3://{bucket}/{prefix}"),
    }
}
