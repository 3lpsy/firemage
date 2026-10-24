use crate::VolumeForm;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Notice};
use firemage_webui_routes::{StorageTab, VmTab, vm_tab_path};
use firemage_wire::{MAX_VOLUMES, VOLUME_MAX_MIB, VOLUME_MIN_MIB};

/// VM form rows. For a saved VM (`vm_id` set), rows whose disk exists keep their name and size;
/// `available` is false unless the draft is a Persistent managed VM.
#[component]
pub fn VolumeFields(mut value: Signal<Vec<VolumeForm>>, vm_id: String, available: bool) -> Element {
    let mut disks = use_resource(use_reactive((&vm_id,), |(vm_id,)| async move {
        if vm_id.is_empty() {
            return Ok(Vec::new());
        }
        crate::view::fetch(&vm_id).await
    }));
    let with_disk: Vec<String> = disks
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .into_iter()
        .flatten()
        .filter(|volume| volume.disk.is_some())
        .map(|volume| volume.name.clone())
        .collect();
    let locks: Vec<bool> = value
        .read()
        .iter()
        .map(|form| form.is_locked(&with_disk))
        .collect();
    let storage = format!(
        "#{}",
        vm_tab_path(&vm_id, VmTab::Storage(StorageTab::Volumes), None)
    );
    rsx! {
        section { class: "vm-attachments",
            div { class: "heading compact", h3 { "Volume disks" }
                if !vm_id.is_empty() {
                    button { r#type: "button", class: "icon-button", "aria-label": "Refresh volumes", title: "Refresh volumes", onclick: move |_| disks.restart(), Icon { name: "refresh", size: 16 } }
                }
            }
            p { class: "small muted", "Private ext4 disks for this VM. Space is allocated as the guest writes. New volumes and guest paths apply on the next start." }
            if !available { p { class: "small muted", "Volumes need a Persistent managed VM." } }
            if let Some(Err(error)) = disks.read().as_ref() { Notice { message: error.clone() } }
            for (index, locked) in locks.into_iter().enumerate() {
                div { class: "attachment-row",
                    div { class: "attachment-fields",
                        label { class: "field", r#for: "volume-name-{index}", span { "Name" }
                            input { id: "volume-name-{index}", required: true, placeholder: "cache", disabled: locked, value: "{value.read()[index].name}", oninput: move |event| value.write()[index].name = event.value() }
                        }
                        label { class: "field", r#for: "volume-path-{index}", span { "Guest directory" }
                            input { id: "volume-path-{index}", required: true, placeholder: "/cache", value: "{value.read()[index].guest_path}", oninput: move |event| value.write()[index].guest_path = event.value() }
                        }
                        div { class: "field",
                            div { class: "destination-field-label",
                                label { r#for: "volume-size-{index}", "Size (MiB)" }
                                button { r#type: "button", class: "icon-button danger subtle", disabled: locked, "aria-label": "Remove volume {index + 1}", title: "Remove volume", onclick: move |_| { value.write().remove(index); }, Icon { name: "close" } }
                            }
                            input { id: "volume-size-{index}", r#type: "number", min: "{VOLUME_MIN_MIB}", max: "{VOLUME_MAX_MIB}", disabled: locked, value: "{value.read()[index].size_mib}", oninput: move |event| value.write()[index].size_mib = event.value() }
                        }
                    }
                    if locked {
                        p { class: "small muted", "This volume has a disk, so its name and size are fixed. "
                            a { href: "{storage}", target: "_blank", rel: "noopener", "Delete the disk" }
                            " to change them."
                        }
                    }
                }
            }
            if value.read().is_empty() { p { class: "small muted", "No volumes." } }
            button { r#type: "button", disabled: !available || value.read().len() >= MAX_VOLUMES, onclick: move |_| value.write().push(VolumeForm::default()), "+ Add volume" }
        }
    }
}
