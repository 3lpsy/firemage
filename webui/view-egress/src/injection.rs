use crate::model::Draft;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_component_value_source::ValueSource;
use serde_json::{Value, json};

#[component]
pub fn Injection(mut draft: Signal<Draft>, index: usize) -> Element {
    let rows = draft
        .read()
        .rules
        .get(index)
        .and_then(|rule| rule.get("_headers"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rsx! {
        details { class: "egress-credentials",
            summary { "Credentials and request signing" }
            p { class: "small muted", "Added after policy checks. Secret values remain outside the guest." }
            for (header_index, header) in rows.iter().enumerate() {
                div { class: "egress-rule",
                    div { class: "heading compact",
                        label { class: "field", r#for: "rule-{index}-header-{header_index}-name", span { "Header name" }
                            input { id: "rule-{index}-header-{header_index}-name", value: header["name"].as_str().unwrap_or_default(), placeholder: "Authorization",
                                oninput: move |event| set_header(&mut draft.write(), index, header_index, "name", json!(event.value())),
                            }
                        }
                        button { r#type: "button", class: "danger subtle", "aria-label": "Remove header {header_index + 1}",
                            onclick: move |_| {
                                if let Some(headers) = draft.write().rules.get_mut(index)
                                    .and_then(|rule| rule.get_mut("_headers")).and_then(Value::as_array_mut)
                                    && header_index < headers.len() {
                                    headers.remove(header_index);
                                }
                            }, "Remove"
                        }
                    }
                    ValueSource { label: "Header value", id: "rule-{index}-header-{header_index}", value: header["value"].clone(), prefix: true,
                        onchange: move |value| set_header(&mut draft.write(), index, header_index, "value", value),
                    }
                }
            }
            button { r#type: "button", onclick: move |_| {
                let mut draft = draft.write();
                let Some(rule) = draft.rules.get_mut(index).and_then(Value::as_object_mut) else { return };
                let header = json!({"name":"Authorization","value":{"secret":"","prefix":"Bearer "}});
                match rule.get_mut("_headers") {
                    Some(Value::Array(headers)) => headers.push(header),
                    _ => { rule.insert("_headers".into(), Value::Array(vec![header])); }
                }
            }, "+ Add injected header" }
            Signing { draft, index }
        }
    }
}

fn set_header(draft: &mut Draft, index: usize, row: usize, field: &str, value: Value) {
    if let Some(header) = draft
        .rules
        .get_mut(index)
        .and_then(|rule| rule.get_mut("_headers"))
        .and_then(|headers| headers.get_mut(row))
        .and_then(Value::as_object_mut)
    {
        header.insert(field.into(), value);
    }
}

#[component]
fn Signing(mut draft: Signal<Draft>, index: usize) -> Element {
    let signing = draft
        .read()
        .rules
        .get(index)
        .and_then(|rule| rule.get("signing"))
        .cloned()
        .unwrap_or_default();
    let controls = use_context::<crate::upstream::Controls>();
    let providers = use_resource(|| async {
        firemage_webui_provider_api::get("/v1/credential-providers").await
    });
    let kind = signing["kind"].as_str().unwrap_or("none");
    rsx! {
        fieldset { class: "egress-section",
            legend { "Request signing"
                Info { title: "Signing upstream requests",
                    p { "AWS SigV4 signs requests for the selected region and service using your named credentials. HMAC SHA-256 adds a signature to the configured header. Signing happens after authorization and header injection." }
                    p { "Choose the format expected by the upstream service. HMAC signs METHOD, path with query, Unix timestamp, and the lowercase body SHA-256 joined with newlines. The timestamp is sent in x-firemage-date." }
                }
            }
            div { class: "radio-group",
                for (choice, label) in [("none", "None"), ("aws_sigv4", "AWS SigV4"), ("aws_provider", "AWS provider"), ("hmac_sha256", "HMAC SHA-256")] {
                    label { input { r#type: "radio", name: "rule-{index}-signing", checked: kind == choice,
                        onchange: move |_| {
                            let mut draft = draft.write();
                            let Some(rule) = draft.rules.get_mut(index).and_then(Value::as_object_mut) else { return };
                            let signing = match choice {
                            "aws_provider" => json!({"kind":choice,"region":"","service":"","provider":""}),
                            "aws_sigv4" => json!({"kind":choice,"region":"","service":"","access_key":{"secret":""},"secret_key":{"secret":""}}),
                            "hmac_sha256" => json!({"kind":choice,"key":{"secret":""},"header":"X-Signature","prefix":""}),
                                _ => Value::Null,
                            };
                            rule.insert("signing".into(), signing);
                        },
                    } "{label}" }
                }
            }
            if matches!(kind, "aws_sigv4" | "aws_provider") {
                div { class: "form-grid",
                    SigningField { draft, index, name: "region", label: "AWS region" }
                    SigningField { draft, index, name: "service", label: "AWS service" }
                }
                if kind == "aws_provider" {
                    label { class: "field", r#for: "rule-{index}-signing-provider", span {"AWS credential provider"}
                        ResourceSelect { id: format!("rule-{index}-signing-provider"), value: crate::model::string(&signing,"provider"), placeholder: "Choose AWS provider", unavailable_disabled: true,
                            options: providers.read().as_ref().and_then(|r|r.as_ref().ok()).and_then(Value::as_array).into_iter().flatten().filter(|row|row["owner_id"] == controls.owner && matches!(row["source"]["kind"].as_str(),Some("stored-aws"|"ec2-imds-v2"))).map(|row|(crate::model::string(row,"id"),crate::model::string(row,"name"))).collect(),
                            onchange: move |id| set_signing_field(&mut draft.write(), index, "provider", json!(id)),
                        }
                    }
                    if let Some(Err(message))=providers.read().as_ref() {Notice {message:message.clone()}}
                } else {
                for (name, label) in [("access_key", "Access key"), ("secret_key", "Secret key"), ("session_token", "Session token (optional)")] {
                    ValueSource { label, id: "rule-{index}-signing-{name}", value: signing[name].clone(),
                        onchange: move |value| set_signing_field(&mut draft.write(), index, name, value),
                    }
                }
            }
            }
            if kind == "hmac_sha256" {
                SigningField { draft, index, name: "header", label: "Signature header" }
                SigningField { draft, index, name: "prefix", label: "Signature prefix (optional)" }
                ValueSource { label: "HMAC key", id: "rule-{index}-signing-key", value: signing["key"].clone(),
                    onchange: move |value| set_signing_field(&mut draft.write(), index, "key", value),
                }
            }
        }
    }
}
fn set_signing_field(draft: &mut Draft, index: usize, name: &str, value: Value) {
    if let Some(signing) = draft
        .rules
        .get_mut(index)
        .and_then(|rule| rule.get_mut("signing"))
        .and_then(Value::as_object_mut)
    {
        signing.insert(name.into(), value);
    }
}

#[component]
fn SigningField(
    mut draft: Signal<Draft>,
    index: usize,
    name: &'static str,
    label: &'static str,
) -> Element {
    let value = draft
        .read()
        .rules
        .get(index)
        .and_then(|rule| rule.get("signing"))
        .and_then(|signing| signing.get(name))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    rsx! {
        label { class: "field", r#for: "rule-{index}-signing-{name}", span { "{label}" }
            input { id: "rule-{index}-signing-{name}", value,
                oninput: move |event| set_signing_field(&mut draft.write(), index, name, json!(event.value())),
            }
        }
    }
}
