use dioxus::prelude::*;
use firemage_webui_component_controls::{SectionHeading, is_vm_stopped};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub(crate) fn RootDisk(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut editing = use_signal(|| false);
    let mut rebuilding = use_signal(|| None::<bool>);
    let spec = &vm["spec"];
    let growable = super::form::is_growable(spec);
    let stopped = is_vm_stopped(&vm);
    let active = super::form::is_maintenance_active(&vm);
    let updatable = super::form::is_updatable(spec);
    let job = spec["kind"] == "job";
    let title = if job {
        "Refresh base image"
    } else {
        "Rebuild root disk"
    };
    let size = spec["rootfs"]["size_mib"].as_u64();
    let source = spec["rootfs"]["kind"].as_str().unwrap_or("External");
    let at_limit = size.is_some_and(|size| size >= firemage_wire::MAX_OCI_DISK_MIB);
    rsx! {
        SectionHeading { title: "Root Disk", help_title: "Root disk space",
            help: growable.then(|| rsx! {
                    p { "Stop the VM to increase its root disk size. Size increases take effect on the next start. Firemage expands both the disk and its filesystem, preserving existing files." }
            }),
            if auth.is_admin() && growable {
                button { disabled: active || !stopped || at_limit || size.is_none(), onclick: move |_| editing.set(true), "Increase size" }
            }
            if auth.is_admin() && updatable {
                button { disabled: active || !stopped, onclick: move |_| rebuilding.set(Some(false)), "{title}" }
            }
        }
        if updatable {
            p { class: "small muted", "Repull the configured tag or choose another image. Stop the VM first." }
        }
        if vm["maintenance_operation"].is_object() {
            div { class: "root-maintenance-summary", role: "status",
                super::progress::MaintenanceProgress { operation: vm["maintenance_operation"].clone() }
                if auth.is_admin() {
                    button { onclick: move |_| rebuilding.set(Some(true)), if active { "View progress" } else { "View result" } }
                }
            }
        }
        if updatable { super::helper::GuestHelper { vm: vm.clone(), onchanged } }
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
        if let Some(observing) = rebuilding() {
            super::rebuild::RebuildRootDisk { vm: vm.clone(), observing,
                onclose: move |_| rebuilding.set(None), onchanged }
        }
    }
}
