use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Modal};

/// Stop, delete VM and delete run confirmations; `confirm` names the pending action.
#[component]
pub fn Confirmations(
    confirm: Signal<String>,
    delete_snapshots: Signal<bool>,
    onaction: EventHandler<String>,
) -> Element {
    let mut close = move || confirm.set(String::new());
    match confirm().as_str() {
        "delete" => rsx! {
            Modal { title: "Delete virtual machine?", onclose: move |_| close(),
                p { "This deletes the VM and its managed disks. Download any output you need first." }
                label { class: "checkbox-row switch-row",
                    span { "Also delete snapshots taken from this VM" }
                    input { class: "toggle-switch", r#type: "checkbox", role: "switch", checked: delete_snapshots(), onchange: move |event| delete_snapshots.set(event.checked()) }
                }
                p { class: "small muted", "Snapshots are kept in the snapshot library unless selected above. Shared kernels, file assets and secrets are kept." }
                div { class: "actions end",
                    button { onclick: move |_| close(), "Cancel" }
                    button { class: "danger", onclick: move |_| { onaction.call("delete".into()); close(); }, "Delete VM" }
                }
            }
        },
        "stop" => rsx! {
            Confirm {
                title: "Stop virtual machine?",
                description: "This immediately stops the process. Guest applications may not finish writing their output. Shut down requests a guest shutdown when supported by its init.",
                label: "Stop VM",
                onclose: move |_| close(),
                onconfirm: move |_| { onaction.call("stop".into()); close(); },
            }
        },
        "delete-run" => rsx! {
            Confirm {
                title: "Delete run?",
                description: "This removes the run's disk, serial output and Firecracker logs. The VM definition and its base disk are kept.",
                label: "Delete run",
                onclose: move |_| close(),
                onconfirm: move |_| { onaction.call("delete-run".into()); close(); },
            }
        },
        _ => rsx! {},
    }
}
