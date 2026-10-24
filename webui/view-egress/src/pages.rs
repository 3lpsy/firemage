use crate::{catalog::navigate, catalog_model, policy_page::PolicyEditor, proxy_page::ProxyPage};
use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_component_layout::AccessRequired;
use firemage_webui_provider_api::{encode, get, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

/// Edits the policy, or opens the create page prefilled from it when `duplicate`.
#[component]
pub fn PolicyPage(id: String, duplicate: bool) -> Element {
    let auth = use_auth();
    let row = use_resource(move || {
        let path = format!("/v1/egress/policies/{}", encode(&id));
        async move { get(&path).await }
    });
    // Members get the notice before any loader result, including a 404.
    if !auth.is_admin() {
        return rsx! { AccessRequired { resource: "an egress policy", href: "#egress/policies", page: "Egress" } };
    }
    rsx! {
        match row.read().as_ref() {
            Some(Ok(value)) => rsx! { PolicyEditor { value: if duplicate { catalog_model::duplicate_source(value) } else { value.clone() },
                onclose: |_| navigate("policies"), onsaved: |value: Value| navigate(&format!("policies/{}",text(&value,"id"))) } },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } },
            None => rsx! { p { "Loading policy…" } },
        }
    }
}

/// Edits the proxy; Cancel and save return to its inspector.
#[component]
pub fn ProxyEditPage(id: String) -> Element {
    let auth = use_auth();
    let drawer = format!("proxies/{id}");
    let row = use_resource(move || {
        let path = format!("/v1/egress/proxies/{}", encode(&id));
        async move { get(&path).await }
    });
    if !auth.is_admin() {
        return rsx! { AccessRequired { resource: "an upstream proxy", href: "#egress/proxies", page: "Egress" } };
    }
    rsx! {
        match row.read().as_ref() {
            Some(Ok(value)) => rsx! { ProxyPage { value: value.clone(),
                onclose: move |_| navigate(&drawer), onsaved: |value: Value| navigate(&format!("proxies/{}",text(&value,"id"))) } },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } },
            None => rsx! { p { "Loading proxy…" } },
        }
    }
}

/// Create page from the catalog; saving opens the new proxy's inspector.
#[component]
pub fn ProxyCreatePage() -> Element {
    rsx! { ProxyPage { onclose: |_| navigate("proxies"), onsaved: |value: Value| navigate(&format!("proxies/{}",text(&value,"id"))) } }
}
