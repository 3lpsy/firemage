//! Optional interactive guest shell and its VM configuration controls.
mod bridge;
mod connection;
mod console;
mod fullscreen;
mod header;
mod kill;
mod settings;
mod tabs;
mod target;
mod terminal_fields;
mod terminal_form;
use bridge::ShellHandle;
use connection::{Connection, Verb};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Notice, VmUpdateHint, is_vm_update_allowed};
use firemage_webui_provider_api::{get, text, update_vm, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
pub use fullscreen::FullScreenShell;
use serde_json::{Value, json};
pub use settings::Settings;
use tabs::{Tab, TabState};
pub use target::Target;
use terminal_fields::TerminalFields;
pub use terminal_form::{SessionRow, TerminalForm};

#[component]
pub fn WebShell(vm: Value, onchanged: EventHandler<()>) -> Element {
    let id = text(&vm, "id");
    rsx! {
        style { {include_str!("shell.css")} }
        for key in [id] {
            ShellView { key: "{key}", vm: vm.clone(), onchanged }
        }
    }
}

#[component]
fn ShellView(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let id = text(&vm, "id");
    let state = text(&vm, "state");
    let enabled = vm["spec"]["web_terminal"].is_object();
    let mut updates = use_vm_updates(&vm);
    let status = updates
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let can_edit = is_vm_update_allowed(&vm, &status, "web_terminal");
    rsx! {
        Notice { message: error() }
        if enabled && status["legacy_shell"] == true {
            p { class: "small muted", "Legacy guest helper. Restart with an updated guest image to protect shell access from other guest users." }
        }
        if vm["spec"]["socket"].is_string() {
            header::Header {}
            p { class: "muted", "Web Terminal requires a VM managed by Firemage." }
        } else if !auth.is_admin() {
            header::Header {}
            p { class: "muted", "Administrator access is required for Web Shell." }
        } else if !enabled {
            header::Header { actions: rsx! {
                button { disabled: busy() || !can_edit,
                    onclick: move |_| {
                        let id = id.clone();
                        busy.set(true); error.set(String::new());
                        spawn(async move {
                            let result = async {
                                let current = get(&format!("/v1/vms/{id}")).await?;
                                let mut spec = current["spec"].clone();
                                spec["web_terminal"] = json!({"command":["/bin/sh","-i"]});
                                update_vm(&current, spec, &auth.csrf()).await
                            }.await;
                            match result { Ok(_) => onchanged.call(()), Err(message) => error.set(message) }
                            updates.restart();
                            busy.set(false);
                        });
                    }, Icon { name: "plus", size: 16 } "Enable shell access"
                }
            } }
            p { "Enable shell access to open an interactive guest shell in the browser or CLI." }
            p { class: "small muted", "Managed OCI images start the helper automatically. Custom images must start firemage-guest from their own init." }
            VmUpdateHint { vm: vm.clone(), status, field: "web_terminal" }
        } else if state != "running" {
            header::Header {}
            p { class: "muted", if state == "paused" { "Resume the VM to open a shell." } else { "Start the VM to open a shell." } }
        } else {
            console::Console { vm: vm.clone(), csrf: auth.csrf() }
        }
    }
}
