use crate::{Target, console::Console};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, get, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

/// The Web Shell alone on `#vms/{id}/shell[/{session}]`: no sidebar or page chrome, and the
/// terminal fills the window. It uses the panel's ticket and session checks.
#[component]
pub fn FullScreenShell(id: String, session: Option<String>) -> Element {
    let auth = use_auth();
    let path = format!("/v1/vms/{}", encode(&id));
    let vm = use_resource(move || {
        let path = path.clone();
        async move { get(&path).await }
    });
    let loaded = vm.read().clone();
    let back = loaded
        .as_ref()
        .and_then(|vm| vm.as_ref().ok())
        .map(|vm| text(&vm["spec"], "name"))
        .filter(|name| !name.is_empty())
        .map_or_else(|| "Back to VM".to_owned(), |name| format!("Back to {name}"));
    rsx! {
        style { {include_str!("shell.css")} }
        div { class: "web-shell-full",
            a { class: "shell-back", href: "#vms/{id}/web-shell", "{back}" }
            match loaded {
                None => rsx! { p { class: "muted", "Loading…" } },
                Some(Err(error)) => rsx! { Notice { message: error } },
                Some(Ok(vm)) => match unavailable(&vm, auth.is_admin(), session.as_deref()) {
                    Some(reason) => rsx! { p { class: "muted", "{reason}" } },
                    None => rsx! {
                        Console { key: "{id}:{session:?}", vm, csrf: auth.csrf(), initial: Some(Target::from_name(session.as_deref())), full: true }
                    },
                },
            }
        }
    }
}

/// Why a VM cannot open a shell right now, in the panel's words. The route's session name is
/// checked before it reaches a ticket or a tab.
pub(crate) fn unavailable(
    vm: &Value,
    is_admin: bool,
    session: Option<&str>,
) -> Option<&'static str> {
    let state = vm["state"].as_str().unwrap_or_default();
    let is_invalid = |name: &str| firemage_guest_protocol::validate_session_name(name).is_err();
    Some(if session.is_some_and(is_invalid) {
        "This link names an invalid shell session."
    } else if vm["spec"]["socket"].is_string() {
        "Web Terminal requires a VM managed by Firemage."
    } else if !is_admin {
        "Administrator access is required for Web Shell."
    } else if !vm["spec"]["web_terminal"].is_object() {
        "Shell access is off for this VM."
    } else if state == "paused" {
        "Resume the VM to open a shell."
    } else if state != "running" {
        "Start the VM to open a shell."
    } else {
        return None;
    })
}

#[cfg(test)]
#[path = "tests/fullscreen_tests.rs"]
mod tests;
