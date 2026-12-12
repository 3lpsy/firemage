use crate::fields::Fields;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;

#[component]
pub fn Storage(
    fields: Fields,
    existing: bool,
    owner: String,
    onconfigure: EventHandler<String>,
) -> Element {
    let Fields {
        kernel,
        mut source,
        rootfs,
        rootfs_sha,
        rootfs_size,
        registry,
        mut connection,
        ..
    } = fields;
    rsx! {
        if (fields.mode)() == "socket" {
            p { class: "small muted", "The external process manages its boot disks." }
        } else {
            crate::kernel::KernelPicker { selected: kernel }
            if !kernel().is_empty() { p { class: "small muted", "Kernel downloads use the catalog source connection. " Link { to: "/kernels", "Manage kernels" } } }
            fieldset { legend { "Root disk source" },
                div { class: "radio-group",
                    for (value, label) in [("oci", "OCI Image"), ("local", "Local Disk"), ("remote", "Remote Disk")] {
                        label { input { r#type: "radio", name: "asset-source", value, checked: source() == value,
                            onchange: move |_| { source.set(value.into()); if connection().is_none() { connection.set(Some(firemage_wire::OutboundConnection::direct())); } } } "{label}" }
                    }
                }
            }
            Field { label: match source().as_str() { "remote" => "Root disk HTTPS URL", "oci" => "OCI image reference (tag or digest)", _ => "Root disk path on host" },
                id: "vm-rootfs", value: rootfs, required: true }
            if source() == "remote" { Field { label: "Root disk SHA-256", id: "vm-rootfs-sha", value: rootfs_sha, required: true } }
            if source() == "oci" {
                Field { label: "Root disk size (MiB)", id: "vm-rootfs-size", value: rootfs_size, kind: "number", required: true }
                details { class: "vm-form-registry", summary { "Registry access" }, crate::registry_fields::RegistryFields { value: registry } }
            }
            if matches!(source().as_str(), "oci" | "remote") { ResourceConnectionField { id: "vm-rootfs-connection", owner, value: connection(), onchange: move |value| connection.set(Some(value)) } }
            button { r#type: "button", onclick: move |_| onconfigure.call("storage".into()), "Configure initrd and additional drives" }
            if existing {
                p { class: "small muted",
                    if (fields.kind)() == "job" {
                        "Image changes apply to future runs. Use Storage → Root Disk → Refresh base image to repull the same tag."
                    } else {
                        "Change a prepared root disk image with Storage → Root Disk → Rebuild root disk. Root data is lost; volumes are kept."
                    }
                }
            }
        }
    }
}
