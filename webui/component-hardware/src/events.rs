use crate::{api, labels};
use dioxus::prelude::*;
use firemage_hardware_types::*;
use firemage_webui_component_controls::{Icon, Notice, size};
use firemage_webui_provider_api::timestamp;
use uuid::Uuid;

#[component]
pub fn Events(
    #[props(default)] vm: Option<Uuid>,
    #[props(default)] run: Option<Uuid>,
    #[props(default)] device: Option<Uuid>,
) -> Element {
    let pagination = firemage_webui_component_controls::use_cursor_pagination(format!(
        "{vm:?}/{run:?}/{device:?}"
    ));
    let mut refresh = use_signal(|| 0);
    let records = use_resource(move || {
        let _ = refresh();
        let mut path = format!("/v1/hardware/events?limit={}", pagination.size());
        for (key, id) in [("vm", vm), ("run", run), ("device", device)] {
            if let Some(id) = id {
                path.push_str(&format!("&{key}={id}"));
            }
        }
        if let Some(cursor) = pagination.before() {
            path.push_str(&format!("&before={cursor}"));
        }
        async move { api::read::<HardwareEventPage>(&path).await }
    });
    rsx! {
        section { class: "hardware-device-section",
            div { class: "heading compact", h3 { "Hardware activity" }
                button { class: "icon-button", "aria-label": "Refresh hardware activity", onclick: move |_| refresh += 1, Icon { name: "refresh" } }
            }
            p { class: "small muted", "Recorded operations, traffic and raw USB transfer totals. Device contents, pairing credentials and GATT values are never recorded. Opaque service streams show a port." }
            match records.read().as_ref() {
                None => rsx! { p { class: "muted", "Loading activity…" } },
                Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                Some(Ok(page)) => rsx! {
                    if page.events.is_empty() { p { class: "muted", "No recorded hardware activity." } }
                    else { div { class: "hardware-table", table {
                        thead { tr { th { "Time" } th { "Device / VM" } th { "Operation" } th { "Result" } th { "Traffic" } } }
                        tbody { for event in &page.events { tr {
                            td { class: "small", "{timestamp(&serde_json::json!(event.started_at_ms / 1000))}" }
                            td { class: "small mono hardware-identity",
                                if let Some(id) = event.device_id { Link { to: format!("/hardware/devices/{id}"), "{id}" } }
                                div { Link { to: format!("/vms/{}/hardware", event.vm_id), "{event.vm_id}" } }
                            }
                            td { "{labels::method(event.method)} · {operation(event.operation)}"
                                if let Some(port) = event.port { div { class: "small muted", "Port {port}" } }
                            }
                            td { "{verdict(event.verdict)}" div { class: "small muted", "{event.duration_ms} ms" } }
                            td { class: "small", "↑ {size(event.bytes_up)}" div { "↓ {size(event.bytes_down)}" }
                                if let Some(transfers) = event.raw_usb {
                                    div { class: "muted", "{transfers.submitted} submitted · {transfers.completed} completed" }
                                    div { class: "muted", "Transfer errors: {transfers.errors}" }
                                    if transfers.stream_errors != 0 {
                                        div { class: "muted", "Stream errors: {transfers.stream_errors}" }
                                    }
                                }
                            }
                        } } }
                    } } }
                    firemage_webui_component_controls::CursorPager { pagination, count: page.events.len(), next: page.next_cursor, busy: records.pending() }
                },
            }
        }
    }
}

fn operation(value: HardwareOperation) -> &'static str {
    match value {
        HardwareOperation::List => "List",
        HardwareOperation::Listen => "Listen",
        HardwareOperation::Connect => "Connect",
        HardwareOperation::Disconnect => "Disconnect",
        HardwareOperation::PairRecord => "Pair record",
        HardwareOperation::ReadBuid => "Read host identity",
        HardwareOperation::Read => "Read",
        HardwareOperation::Write => "Write",
        HardwareOperation::Notify => "Notify",
        HardwareOperation::Discover => "Discover",
        HardwareOperation::Denied => "Denied",
        HardwareOperation::Attach => "Attach",
        HardwareOperation::Detach => "Detach",
        HardwareOperation::Reconnect => "Reconnect",
        HardwareOperation::Transfer => "Transfer",
        HardwareOperation::RecoveryFailure => "Recovery failure",
    }
}

fn verdict(value: HardwareVerdict) -> &'static str {
    match value {
        HardwareVerdict::Allowed => "Allowed",
        HardwareVerdict::Denied => "Denied",
        HardwareVerdict::Unavailable => "Unavailable",
        HardwareVerdict::Revoked => "Revoked",
        HardwareVerdict::Busy => "Busy",
        HardwareVerdict::Failed => "Failed",
    }
}
