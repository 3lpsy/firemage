use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_component_layout::AccessRequired;
use firemage_webui_component_services::ServiceEditor;
use firemage_webui_provider_api::{encode, get};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::{Page, navigate};
use serde_json::Value;

/// `#services/new`; saving returns to the catalog and refreshes it through `onsaved`.
#[component]
pub fn CreateServicePage(onsaved: EventHandler<()>) -> Element {
    if !use_auth().is_admin() {
        return rsx! { AccessRequired { resource: "a service map", href: "/services", page: "Services" } };
    }
    rsx! { ServiceEditor { initial: Value::Null,
        onclose: |_| navigate(Page::Services),
        onsaved: move |_: Value| { onsaved.call(()); navigate(Page::Services); },
    } }
}

/// `#services/{id}/edit`; Cancel keeps the catalog's expanded row.
#[component]
pub fn EditServicePage(id: String, onsaved: EventHandler<()>) -> Element {
    let auth = use_auth();
    let row = use_resource(move || {
        let path = format!("/v1/service-maps/{}", encode(&id));
        async move { get(&path).await }
    });
    if !auth.is_admin() {
        return rsx! { AccessRequired { resource: "a service map", href: "/services", page: "Services" } };
    }
    rsx! {
        match row.read().as_ref() {
            Some(Ok(initial)) => rsx! { ServiceEditor { initial: initial.clone(),
                onclose: |_| navigate(Page::Services),
                onsaved: move |_: Value| { onsaved.call(()); navigate(Page::Services); },
            } },
            Some(Err(message)) => rsx! { Notice { message: message.clone() } Link { to: "/services", "Back to Services" } },
            None => rsx! { p { role: "status", "Loading service map…" } },
        }
    }
}
