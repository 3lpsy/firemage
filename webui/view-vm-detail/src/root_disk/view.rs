use dioxus::prelude::*;
use firemage_webui_component_controls::{SectionHeading, is_vm_stopped};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub(crate) fn RootDisk(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut editing = use_signal(|| false);
    let spec = &vm["spec"];
    let growable = super::form::is_growable(spec);
    let stopped = is_vm_stopped(&vm);
    let size = spec["rootfs"]["size_mib"].as_u64();
    let source = spec["rootfs"]["kind"].as_str().unwrap_or("External");
    let at_limit = size.is_some_and(|size| size >= firemage_wire::MAX_OCI_DISK_MIB);
    rsx! {
        SectionHeading { title: "Root Disk", help_title: "Root disk space",
            help: growable.then(|| rsx! {
                    p { "Stop the VM to increase its root disk size. Size increases take effect on the next start. Firemage expands both the disk and its filesystem, preserving existing files." }
            }),
            if auth.is_admin() && growable {
                button { disabled: !stopped || at_limit || size.is_none(), onclick: move |_| editing.set(true), "Increase size" }
            }
        }
        dl { class: "key-values",
            dt { "Source" }
            dd { "{source}" }
            if let Some(image) = spec["rootfs"]["image"].as_str() {
                dt { "Image" } dd { class: "mono small", "{image}" }
            }
            if let Some(size) = size {
                dt { "Configured capacity" } dd { "{size} MiB ({size as f64 / 1024.0} GiB)" }
            }
        }
        if growable {
            if at_limit { p { "This root disk is at the 64 GiB limit." } }
        } else if spec["kind"] == "job" {
            p { class: "small muted", "Each Job run gets its own root disk. Change the size in Configure for future runs." }
        } else {
            p { class: "small muted", "In-place growth is available for managed OCI root disks." }
        }
        if editing() {
            super::editor::GrowRootDisk { vm: vm.clone(), onclose: move |_| editing.set(false), onsaved: move |_| {
                editing.set(false);
                onchanged.call(());
            } }
        }
    }
}
