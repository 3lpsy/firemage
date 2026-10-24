//! Host isolation and process limits in the VM inspector.
mod editor;
pub use editor::LimitsEditor;
mod mode;
mod model;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_auth::use_auth;
pub use mode::IsolationMode;
use serde_json::Value;

#[component]
pub fn Security(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut editing = use_signal(|| false);
    let mode = model::mode(&vm["spec"]);
    let guest_agent = serde_json::from_value::<firemage_wire::VmSpec>(vm["spec"].clone())
        .ok()
        .is_some_and(|spec| spec.is_provisioned());
    let limits = model::LimitsDraft::from_spec(&vm["spec"]);
    let memory_ceiling = vm["spec"]["memory_mib"].as_u64().unwrap_or(256)
        + limits.0[0].parse::<u64>().unwrap_or(256);
    rsx! {
        SectionHeading { title: "Host isolation", help_title: "VM security boundaries",
            help: rsx! {
                p { "The isolation mode controls the Firecracker process on the host. A jailed VM uses a private filesystem, non-root host identity, seccomp, and cgroup limits. Guest root does not grant host root." }
                p { "Network access, proxy destinations, guest credentials, and boot file permissions are configured separately. Firemage copies boot assets and never mounts a host directory into the guest." }
                p { "The mode is fixed when the VM is created. Create a new VM to change it. Trusted and external modes require explicit server operator opt-in." }
                if mode == "jailed" { p { "CPU quota can apply while running. Other host limits require restart." } }
            },
            if auth.is_admin() && mode == "jailed" {
                button { onclick: move |_| editing.set(true), Icon { name: "edit", size: 16 } "Edit limits" }
            }
        }
        dl { class: "key-values",
            dt { "Mode" } dd { "{model::label(mode)}" }
            dt { "Guest agent" } dd { if guest_agent { "Enabled" } else { "Disabled" } }
            if guest_agent {
                dt { "Agent path" } dd { code { "/firemage/input/firemage/firemage-guest" } }
            }
            if mode == "jailed" {
                dt { "Host identity" } dd { "Dedicated non-root UID/GID" }
                dt { "Filesystem" } dd { "Private jail" }
                dt { "System calls" } dd { "Firecracker seccomp filter" }
                dt { "Host memory ceiling" }
                dd { "{memory_ceiling} MiB" }
                for (index, (label, _)) in model::DISPLAY.into_iter().enumerate() {
                    dt { "{label}" }
                    dd { "{limits.display(index)}" }
                }
            }
        }
        if mode == "trusted" {
            p { class: "small muted", "Firecracker runs with the service's host permissions. Jailer isolation and managed host limits are not applied." }
        } else if mode == "external" {
            p { class: "small muted", "The external process owner is responsible for host isolation, limits, and lifecycle. Firemage cannot verify or apply those protections." }
        }
        if editing() {
            editor::LimitsEditor { vm: vm.clone(), onclose: move |_| editing.set(false), onsaved: move |_| { editing.set(false); onchanged.call(()); } }
        }
    }
}
