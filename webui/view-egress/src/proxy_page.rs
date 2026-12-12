use crate::{
    catalog_model,
    proxy_fields::{self, AUTHENTICATION, CONNECTION, IDENTITY, TLS},
    proxy_model::ProxyDraft,
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{AliasHint, Field, Notice};
use firemage_webui_component_layout::{
    AccessRequired, Crumb, FormActions, FormHeading, FormPage, FormSection,
};
use firemage_webui_component_layout::{DraftLeaveConfirm, use_draft_guard};
use firemage_webui_provider_api::{encode, get, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

/// Create/Edit upstream proxy page. `selecting` marks the subpage opened from a policy rule; its
/// breadcrumb returns to that policy draft.
#[component]
pub fn ProxyPage(
    #[props(default)] value: Value,
    onclose: EventHandler<()>,
    onsaved: EventHandler<Value>,
    #[props(default)] selecting: bool,
) -> Element {
    let auth = use_auth();
    let initial = ProxyDraft::new(&value);
    let alias = use_signal(|| initial.alias.clone());
    let url = use_signal(|| initial.url.clone());
    let username = use_signal(|| initial.username.clone());
    let password = use_signal(|| initial.password.clone());
    let ca = use_signal(|| initial.ca.clone());
    let pem = use_signal(|| initial.pem.clone());
    let mut dns = use_signal(|| initial.dns);
    let mut udp = use_signal(|| initial.udp);
    let original_draft = use_hook(|| initial.clone());
    let dirty = use_memo(move || {
        ProxyDraft {
            alias: alias(),
            url: url(),
            username: username(),
            password: password(),
            ca: ca(),
            pem: pem(),
            dns: dns(),
            udp: udp(),
        } != original_draft
    });
    let guard = use_draft_guard(dirty, onclose);
    let secrets = use_resource(|| async { get("/v1/secrets").await });
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    if !auth.is_admin() {
        return rsx! { AccessRequired { resource: "an upstream proxy", href: "/egress/proxies", page: "Egress" } };
    }
    let draft = ProxyDraft {
        alias: alias(),
        url: url(),
        username: username(),
        password: password(),
        ca: ca(),
        pem: pem(),
        dns: dns(),
        udp: udp(),
    };
    let id = text(&value, "id");
    let existing = !id.is_empty();
    let stored = existing.then(|| initial.alias.clone());
    let previous = stored.clone();
    let catalog = Crumb::link("Upstream proxies", "/egress/proxies");
    let heading = FormHeading {
        crumbs: if selecting {
            vec![Crumb::link("Back to policy draft", "/egress/policies")]
        } else if existing {
            vec![
                catalog,
                Crumb::link(initial.alias, format!("/egress/proxies/{id}")),
            ]
        } else {
            vec![catalog]
        },
        current: if existing { "Edit" } else { "Create" }.into(),
        title: if existing {
            "Edit upstream proxy"
        } else {
            "Create upstream proxy"
        }
        .into(),
    };
    let actions = FormActions {
        hint: "Proxy failures never fall back to direct access.".into(),
        submit: if busy() {
            "Applying…"
        } else if existing {
            "Save proxy"
        } else {
            "Create proxy"
        }
        .into(),
        busy: busy(),
        blocked: false,
    };
    let (count, live) = (
        catalog_model::usage(&value, "vm"),
        catalog_model::running(&value),
    );
    let policies = catalog_model::usage(&value, "policy");
    let impact = if existing && count > 0 {
        rsx! { p { class: "notice", "Updates {policies} policies and {count} VMs, including {live} running or paused. Existing egress connections close and guest programs reconnect." } }
    } else if selecting {
        rsx! { p { class: "small muted", "Creates a reusable proxy and selects it in your policy draft. It remains available if you cancel the policy." } }
    } else {
        rsx! {}
    };
    let capability = value["udp_capability"].clone();
    let summaries = (
        draft.connection_summary(),
        draft.authentication_summary(),
        draft.tls_summary(),
    );
    rsx! {
        DraftLeaveConfirm { guard, name: "Upstream proxy" }
        FormPage { class: "proxy-editor-page", heading, error, actions, impact,
            onback: if selecting { Some(EventHandler::new(move |_| guard.close())) } else { None },
            sections: proxy_fields::SECTIONS.to_vec(),
            index_label: "Proxy configuration sections",
            disabled: busy(),
            oncancel: move |_| guard.close(),
            onsubmit: move |_| {
                if busy() { return; }
                let mut body = match draft.input(stored.as_deref()) { Ok(body) => body, Err(message) => { error.set(message); return; } };
                let path = if existing { body["revision"] = value["revision"].clone(); format!("/v1/egress/proxies/{}", encode(&id)) } else { "/v1/egress/proxies".into() };
                busy.set(true); error.set(String::new());
                spawn(async move {
                    match request(if existing { "PUT" } else { "POST" }, &path, Some(body), &auth.csrf()).await {
                        Ok(saved) => { guard.saved(); onsaved.call(saved); }, Err(message) => error.set(message),
                    }
                    busy.set(false);
                });
            },
            notices: rsx! { if let Some(Err(message)) = secrets.read().as_ref() { Notice { message: message.clone() } } },
            FormSection { spec: IDENTITY, summary: alias(),
                Field { label: "Alias", id: "proxy-alias", value: alias, required: true }
                AliasHint { kind: "upstream proxy alias", value: alias().trim().to_owned(), previous,
                    hint: "Letters, digits and dashes. Unique within the owner account. Policies keep their reference when the alias changes." }
            }
            FormSection { spec: CONNECTION, summary: summaries.0,
                Field { label: "Proxy URL", id: "proxy-url", value: url, required: true, placeholder: "https://proxy.example.com:3129" }
                p { class: "small muted", "Supports http://, https:// and socks5://. Keep credentials out of the URL." }
                label { class: "field", r#for: "proxy-dns", span { "Destination DNS" }
                    select { id: "proxy-dns", value: if dns()==firemage_wire::DestinationDns::Server {"server"} else {"proxy"}, onchange: move |event| dns.set(if event.value()=="server" {firemage_wire::DestinationDns::Server} else {firemage_wire::DestinationDns::Proxy}),
                        option { value:"server", selected: dns() == firemage_wire::DestinationDns::Server, "Server" } option { value:"proxy", selected: dns() == firemage_wire::DestinationDns::Proxy, "Proxy" }
                    }
                }
                p { class: "small muted", "Server DNS validates and pins destination addresses. Proxy DNS requires a host-authorized delegation for destination names." }
                label { class: "switch-row", r#for: "proxy-udp", span { "UDP forwarding" }
                    input { id: "proxy-udp", class: "toggle-switch", r#type: "checkbox", role: "switch", checked: udp(), disabled: !url().trim().starts_with("socks5://") && !udp(), onchange: move |event| udp.set(event.checked()) }
                }
                p { class: "small muted", "SOCKS5 only. Availability is checked when a UDP association connects. Separate relay addresses require locked host grants." }
                crate::proxy_fields::UdpCapability { value: capability }

            }
            FormSection { spec: AUTHENTICATION, summary: summaries.1, proxy_fields::Authentication { username, password, secrets } }
            FormSection { spec: TLS, summary: summaries.2, proxy_fields::Tls { ca, pem, secrets } }
        }
    }
}
