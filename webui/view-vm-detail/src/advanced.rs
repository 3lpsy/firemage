use dioxus::prelude::*;
use firemage_webui_component_code::{CodeEditor, Syntax};
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::{pretty, request};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};
#[component]
pub fn Advanced(id: String, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut method = use_signal(|| "GET".to_owned());
    let path = use_signal(|| "/".to_owned());
    let body = use_signal(|| "{}".to_owned());
    let mut output = use_signal(String::new);
    let mut error = use_signal(String::new);
    rsx! {
        h3 {
            "Firecracker API"
            Info { title: "Raw API access",
                "Send a request to this VM's Firecracker socket. Jailed VMs permit only operations that preserve managed isolation. Other writes can change runtime state outside the saved definition."
            }
        }
        Notice { message: error() }
        if auth.is_admin() {
            form {
                onsubmit: move |e| {
                    e.prevent_default();
                    let id = id.clone();
                    let body = if method() == "GET" {
                        None
                    } else {
                        match serde_json::from_str::<Value>(&body()) {
                            Ok(v) => Some(v),
                            Err(e) => {
                                error.set(e.to_string());
                                return;
                            }
                        }
                    };
                    error.set(String::new());
                    spawn(async move {
                        match request(
                                "POST",
                                &format!("/v1/vms/{id}/firecracker"),
                                Some(json!({ "method" : method(), "path" : path(), "body" : body })),
                                &auth.csrf(),
                            )
                            .await
                        {
                            Ok(v) => {
                                output.set(pretty(&v));
                                onchanged.call(());
                            }
                            Err(e) => error.set(e),
                        }
                    });
                },
                label { class: "field", r#for: "raw-method",
                    span { "Method" }
                    select {
                        id: "raw-method",
                        value: "{method}",
                        onchange: move |e| method.set(e.value()),
                        for value in ["GET", "PUT", "PATCH"] {
                            option { value, selected: method() == value, "{value}" }
                        }
                    }
                }
                Field {
                    label: "API path",
                    id: "raw-path",
                    value: path,
                    required: true,
                }
                if method() != "GET" {
                    CodeEditor {
                        label: "Request JSON",
                        id: "raw-body",
                        value: body,
                        syntax: Syntax::Json,
                        rows: 5,
                    }
                }
                button { r#type: "submit", "Send request" }
            }
            if !output().is_empty() {
                pre { class: "console", "{output}" }
            }
        } else {
            p { class: "muted", "Administrator access is required." }
        }
    }
}
