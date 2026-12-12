use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_component_layout::AccessRequired;
use firemage_webui_provider_api::{encode, get};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::{Page, navigate};
use serde_json::Value;

#[component]
pub fn CreateMountPage() -> Element {
    let auth = use_auth();
    if !auth.is_admin() {
        return rsx! { AccessRequired { resource: "a mount", href: "/mounts", page: "Mounts" } };
    }
    rsx! { crate::editor::MountEditor {
        initial: Value::Null,
        onclose: move |_| navigate(Page::Mounts),
        onsaved: move |_| navigate(Page::Mounts),
    } }
}

#[component]
pub fn EditMountPage(id: String) -> Element {
    let auth = use_auth();
    let mount = use_resource(move || {
        let path = format!("/v1/mounts/{}", encode(&id));
        async move { get(&path).await }
    });
    if !auth.is_admin() {
        return rsx! { AccessRequired { resource: "a mount", href: "/mounts", page: "Mounts" } };
    }
    rsx! {
        match mount.read().as_ref() {
            Some(Ok(initial)) if initial["owner_id"] == auth.session.read()["user"]["id"] => rsx! {
                crate::editor::MountEditor {
                    initial: initial.clone(),
                    onclose: move |_| navigate(Page::Mounts),
                    onsaved: move |_| navigate(Page::Mounts),
                }
            },
            Some(Ok(_)) => rsx! { Notice { message: "Only the mount owner can edit its definition." } Link { to: "/mounts", "Back to Mounts" } },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } Link { to: "/mounts", "Back to Mounts" } },
            None => rsx! { p { role: "status", "Loading mount…" } },
        }
    }
}
