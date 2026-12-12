use dioxus::prelude::*;
use firemage_hardware_types::*;
use firemage_webui_component_controls::{AliasHint, Field, Notice};
use firemage_webui_component_hardware::{api, labels};
use firemage_webui_provider_api::{request, timestamp};
use firemage_webui_provider_auth::use_auth;

#[component]
pub(crate) fn Observations(
    method: HardwareMethod,
    enabled: bool,
    observations: Vec<HardwareObservation>,
    enrolled: Vec<HardwareIdentity>,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut scan = use_signal(|| None::<HardwareDiscovery>);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(2000).await;
            let Some(current) = scan() else {
                continue;
            };
            if current.expires_at_ms <= js_sys::Date::now() as i64 {
                scan.set(None);
                onchanged.call(());
                continue;
            }
            match api::read::<HardwareDiscovery>(&format!("/v1/hardware/discovery/{}", current.id))
                .await
            {
                Ok(value) => {
                    if scan().as_ref().is_some_and(|scan| scan.id == current.id) {
                        scan.set(Some(value));
                    }
                }
                Err(message) => {
                    if scan().as_ref().is_some_and(|scan| scan.id == current.id) {
                        scan.set(None);
                        error.set(message);
                    }
                }
            }
        }
    });
    let rows: Vec<_> = scan()
        .map(|value| value.observations)
        .unwrap_or(observations)
        .into_iter()
        .filter(|row| !enrolled.contains(&row.identity))
        .collect();
    rsx! {
        section { class: "hardware-discovery hardware-device-section",
            div { class: "heading compact", h2 { "Observed devices" }
                if method == HardwareMethod::Bluetooth {
                    if let Some(current) = scan() { button { disabled: busy(), onclick: move |_| {
                        busy.set(true); error.set(String::new());
                        spawn(async move { match request("DELETE", &format!("/v1/hardware/discovery/{}", current.id), None, &auth.csrf()).await {
                            Ok(_) => { scan.set(None); onchanged.call(()); }, Err(message) => error.set(message),
                        } busy.set(false); });
                    }, "Stop discovery" } }
                    else { button { disabled: busy() || !enabled, onclick: move |_| {
                        busy.set(true); error.set(String::new());
                        spawn(async move { match api::mutate::<_, HardwareDiscovery>("POST", "/v1/hardware/discovery", &serde_json::json!({}), &auth.csrf()).await {
                            Ok(value) => scan.set(Some(value)), Err(message) => error.set(message),
                        } busy.set(false); });
                    }, "Discover devices" } }
                }
            }
            Notice { message: error() }
            if let Some(current) = scan() { p { role: "status", class: "small muted", "Discovering until {timestamp(&serde_json::json!(current.expires_at_ms / 1000))}. Leaving this page lets the bounded scan finish." } }
            if rows.is_empty() { p { class: "muted", "{labels::empty_observations(method)}" } }
            for row in rows { Enroll { key: "{row.id}-{row.revision}", observation: row, onchanged } }
        }
    }
}

#[component]
fn Enroll(observation: HardwareObservation, onchanged: EventHandler<()>) -> Element {
    let auth = use_auth();
    let alias = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    rsx! {
        form { onsubmit: move |event| {
            event.prevent_default(); if busy() { return; }
            if let Err(message) = firemage_wire::ensure_alias("hardware alias", &alias()) { error.set(message.to_string()); return; }
            let body = HardwareEnroll { observation: observation.id, revision: observation.revision, alias: alias() };
            busy.set(true); error.set(String::new());
            spawn(async move { match api::mutate::<_, HardwareDevice>("POST", "/v1/hardware/devices", &body, &auth.csrf()).await {
                Ok(_) => onchanged.call(()), Err(message) => error.set(message),
            } busy.set(false); });
        },
            div { class: "hardware-observation",
                div { strong { "{observation.name}" } p { class: "mono small hardware-identity", "{labels::identity(&observation.identity)}" }
                    if observation.lifetime == HardwareLifetime::Temporary { p { class: "small muted", "Temporary device identity" } }
                }
                Field { label: "Device alias", id: "hardware-alias-{observation.id}", value: alias, required: true, disabled: busy(), placeholder: "development-device" }
                div { class: "hardware-enroll-actions", button { r#type: "submit", disabled: busy(), "Enroll device" } }
            }
            AliasHint { kind: "hardware alias", value: alias(), hint: "" }
            Notice { message: error() }
        }
    }
}
