use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;
use firemage_webui_provider_api::{encode, request, text, use_vm_updates};
use firemage_webui_provider_auth::use_auth;
use serde_json::{Value, json};

#[component]
pub fn UpdateProgress(vm: Value, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut status = use_vm_updates(&vm);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    use_future(move || async move {
        let mut idle_ticks = 0;
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            idle_ticks += 1;
            let active = status
                .read()
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|value| {
                    value["operation"].is_object() && value["operation"]["error"].is_null()
                });
            if !status.pending() && (active || idle_ticks >= 6) {
                status.restart();
                idle_ticks = 0;
            }
        }
    });
    let operation = status
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .map(|value| value["operation"].clone())
        .unwrap_or_default();
    if operation.is_null() {
        return rsx! { Notice { message: error() } };
    }
    let failed = operation["error"].is_string();
    let fields = operation["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    rsx! {
        div { class: if failed { "notice error" } else { "notice" }, role: "status",
            div { class: "actions wrap",
                strong { if failed { "Live update incomplete" } else { "Applying live update…" } }
                if failed && auth.is_admin() {
                    button { disabled: busy(), onclick: move |_| {
                        let path = format!("/v1/vms/{}/actions", encode(&text(&vm, "id")));
                        busy.set(true); error.set(String::new());
                        spawn(async move {
                            if let Err(message) = request("POST", &path, Some(json!({"action":"refresh"})), &auth.csrf()).await {
                                error.set(message);
                            }
                            busy.set(false); status.restart(); onchanged.call(());
                        });
                    }, if busy() { "Retrying…" } else { "Retry update" } }
                }
            }
            p { class: "small", "{fields}" }
            if let Some(message) = operation["error"].as_str() { p { "{message}" } }
        }
        Notice { message: error() }
    }
}
