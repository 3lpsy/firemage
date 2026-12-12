use crate::model::Draft;
use dioxus::prelude::*;
use firemage_webui_view_credentials::CredentialPicker;
use serde_json::{Value, json};

#[component]
pub fn ClientIdentity(mut draft: Signal<Draft>, index: usize) -> Element {
    let rule = draft.read().rules.get(index).cloned().unwrap_or_default();
    let identity = rule["client_identity"]["identity_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let trust = rule["client_identity"]["server_trust_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    rsx! {
        details { class: "egress-client-certificate", open: !identity.is_empty(),
            summary { "HTTPS client certificate" }
            CredentialPicker { id: "egress-{index}-client-identity", label: "Client credential", endpoint: "/v1/identities/page?purpose=https_client", value: identity.clone(),
                onchange: move |id: String| {
                    if let Some(rule) = draft.write().rules.get_mut(index).and_then(Value::as_object_mut) {
                        if id.is_empty() { rule.remove("client_identity"); }
                        else { rule.insert("scheme".into(),json!("https")); rule.insert("client_identity".into(),json!({"identity_id":id})); }
                    }
                }
            }
            if !identity.is_empty() {
                CredentialPicker { id: "egress-{index}-server-trust", label: "Server trust (optional)", endpoint: "/v1/server-trust/page?kind=tls", value: trust,
                    onchange: move |id: String| {
                        if let Some(identity) = draft.write().rules.get_mut(index)
                            .and_then(|rule| rule.get_mut("client_identity")).and_then(Value::as_object_mut) {
                            identity.insert("server_trust_id".into(), if id.is_empty() { Value::Null } else { json!(id) });
                        }
                    }
                }
                p { class: "small muted", "Use an exact HTTPS hostname. Each VM using this rule also needs a grant for this client credential. Firemage presents the certificate to the destination server; it is not used for the upstream proxy." }
            }
        }
    }
}

pub fn ensure_rule(rule: &Value) -> Result<(), String> {
    if rule["client_identity"].is_null() {
        return Ok(());
    }
    let host = rule["rewrite_host"]
        .as_str()
        .unwrap_or_else(|| rule["host"].as_str().unwrap_or_default());
    if rule["scheme"] != "https"
        || host.is_empty()
        || host.contains(['*', '?'])
        || rule["host"]
            .as_str()
            .is_none_or(|host| host.contains(['*', '?']))
    {
        return Err(
            "HTTPS client certificates require an exact HTTPS destination hostname.".into(),
        );
    }
    if rule["client_identity"]["identity_id"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        return Err("Choose an HTTPS client credential.".into());
    }
    Ok(())
}
