use dioxus::prelude::*;
use firemage_webui_component_controls::{Editor, Info, SecretFieldLabel};
use firemage_webui_component_layout::SectionSpec;
use firemage_webui_component_value_source::ValueSource;
use firemage_webui_provider_api::text;
use serde_json::Value;

pub const IDENTITY: SectionSpec = SectionSpec::open("proxy-section-identity", "Identity");
pub const CONNECTION: SectionSpec = SectionSpec::open("proxy-section-connection", "Connection");
pub const AUTHENTICATION: SectionSpec =
    SectionSpec::open("proxy-section-authentication", "Authentication");
pub const TLS: SectionSpec = SectionSpec::closed("proxy-section-tls", "Proxy TLS");
pub const SECTIONS: &[SectionSpec] = &[IDENTITY, CONNECTION, AUTHENTICATION, TLS];

/// Username source and password secret.
#[component]
pub fn Authentication(
    mut username: Signal<Value>,
    password: Signal<String>,
    secrets: Resource<Result<Value, String>>,
) -> Element {
    rsx! {
        ValueSource { label: "Username (optional)", id: "proxy-username", value: username(), plain_text: true, onchange: move |value| username.set(value) }
        SecretSelect { id: "proxy-password-secret", label: "Password secret (optional)", value: password, empty: "No password", secrets }
        p { class: "small muted", "Set both username and password to authenticate, or leave both empty." }
    }
}

/// Custom CA secret, or the stored inline certificates while no secret is selected.
#[component]
pub fn Tls(
    ca: Signal<String>,
    pem: Signal<String>,
    secrets: Resource<Result<Value, String>>,
) -> Element {
    rsx! {
        SecretSelect { id: "proxy-ca-secret", label: "Custom CA secret (optional)", value: ca, secrets,
            empty: if pem().is_empty() { "System trust" } else { "Existing CA certificates" },
            help: rsx! { Info { title: "Custom proxy CA", "For HTTPS proxies using a private CA. The secret contains PEM certificates and stays on the server." } }
        }
        if !pem().is_empty() { Editor { label: "Existing CA certificates (used when no CA secret is selected)", id: "proxy-ca-pem", value: pem, rows: 4 } }
    }
}

/// Secret name select; a saved name missing from the list stays selectable as unavailable.
#[component]
fn SecretSelect(
    id: &'static str,
    label: &'static str,
    mut value: Signal<String>,
    empty: String,
    mut secrets: Resource<Result<Value, String>>,
    help: Option<Element>,
) -> Element {
    let names: Vec<String> = match secrets.read().as_ref() {
        Some(Ok(rows)) => rows
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| text(row, "name"))
            .collect(),
        _ => Vec::new(),
    };
    let loaded = secrets.read().as_ref().is_some_and(Result::is_ok);
    rsx! {
        div { class: "field",
            SecretFieldLabel { id, label, help, onrefresh: move |_| secrets.restart() }
            firemage_webui_component_controls::ResourceSelect { id, disabled: !loaded, value: value(),
                placeholder: empty, options: names.into_iter().map(|name| (name.clone(), name)).collect(),
                onchange: move |name| value.set(name),
            }
            if secrets.read().is_none() { span { class: "small muted", role: "status", "Loading secrets…" } }
            if let Some(Err(message)) = secrets.read().as_ref() { firemage_webui_component_controls::Notice { message: message.clone() } }
        }
    }
}

#[component]
pub fn UdpCapability(value: Value) -> Element {
    let label = match value["state"].as_str() {
        Some("available") => "Available",
        Some("unavailable") => "Unavailable",
        Some("disabled") => "Disabled",
        _ => "Not checked",
    };
    let checked = value["checked_at_ms"]
        .as_u64()
        .map(|time| firemage_webui_provider_api::timestamp(&serde_json::json!(time / 1000)));
    rsx! { p { class: "small", "UDP: {label}" if let Some(time)=checked { " · last check {time}" } } }
}
