use dioxus::prelude::*;
use firemage_webui_component_controls::{Pager, use_pagination};
use firemage_webui_provider_api::{text, timestamp};
use serde_json::Value;

pub fn listener_label(listener: &Value) -> &'static str {
    match listener["mode"].as_str().unwrap_or_default() {
        "tcp" => "TCP",
        "udp" => "UDP",
        "tls-passthrough" => "TLS passthrough",
        "tls-stream" => "TLS stream",
        "http" if listener["tls"].is_object() => "HTTPS",
        "http" => "HTTP",
        _ => "Unknown",
    }
}
pub fn state_label(state: &str) -> &'static str {
    match state {
        "ready" => "Ready",
        "waiting" => "Waiting for VM",
        "disabled" => "Disabled",
        "degraded" => "Degraded",
        "error" => "Error",
        _ => "Unavailable",
    }
}
#[component]
pub fn ServiceSummary(row: Value) -> Element {
    let vms = use_resource(|| async { firemage_webui_provider_api::get("/v1/vms").await });
    let vm_names = vms
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pagination = use_pagination(text(&row, "id"));
    let definition = &row["definition"];
    let listener = &definition["listener"];
    rsx! {div{class:"service-summary",
        dl{class:"key-values",dt{"Listener"}dd{class:"mono",r#"{firemage_webui_provider_api::authority_host(&text(&listener["bind"],"address"))}:{listener["bind"]["port"]}"#}
            dt{"Protocol"}dd{"{listener_label(listener)}"}
            dt{"Monitoring"}dd{if definition["monitoring"]=="metadata"{"Metadata enabled"}else{"Off"}}
            for certificate in row["status"]["certificates"].as_array().into_iter().flatten(){dt{"Earliest certificate expiry"}dd{title:certificate["hostnames"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),r#"{timestamp(&serde_json::json!(certificate["expires_at_ms"].as_i64().unwrap_or_default()/1000))}"#
                if is_expired(certificate["expires_at_ms"].as_i64().unwrap_or_default()){span{class:"danger"," · Expired"}}
            }}
        }
        p{class:"small muted","Routes follow the current active VM run. They never start a job."}
        if let Some(message)=row["status"]["error"].as_str(){p{class:"notice error","{message}"}}
        div{class:"service-table-scroll",table{thead{tr{th{"Route / hostname"}th{"VM / guest port"}th{"Guest TLS"}th{"State"}}}tbody{
            for route in pagination.slice(definition["routes"].as_array().map_or(&[][..], Vec::as_slice)){
                {let status=row["status"]["routes"].as_array().into_iter().flatten().find(|status|status["route_id"]==route["id"]);let vm=row["attachments"].as_array().into_iter().flatten().find(|binding|binding["route_id"]==route["id"]).map(|binding|text(binding,"vm_id"));
                rsx! {tr{
                    td{strong{r#"{text(route,"name")}"#}div{class:"small mono",r#"{route["hostnames"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")}"#}}
                    td{if let Some(vm)=vm{Link{to:format!("/vms/{vm}/services"),{vm_names.iter().find(|row|row["id"]==vm).and_then(|row|row["spec"]["name"].as_str()).unwrap_or("View VM")}}}else{"Not attached"}span{class:"muted",r#" · {route["guest_port"]}"#}
                        if let Some(family)=route["guest_family"].as_str().filter(|family|*family!="auto"){div{class:"small muted",if family=="ipv6"{"IPv6 guest"}else{"IPv4 guest"}}}
                    }
                    td{if listener["mode"]=="tls-passthrough"{"TLS passthrough"}else{r#"{backend_label(&route["backend"])}"#}}
                    td{r#"{state_label(status.and_then(|row|row["state"].as_str()).unwrap_or("waiting"))}"#}
                }} }
            }
        }}}
        Pager { pagination, total: definition["routes"].as_array().map_or(0, Vec::len), label: "Service route pages" }
    }}
}
pub(crate) fn backend_label(backend: &Value) -> &'static str {
    if backend["mode"] != "tls" {
        return "Plaintext";
    }
    match backend["trust"]["mode"].as_str().unwrap_or_default() {
        "system" => "Public roots",
        "ca" => "Private CA",
        "certificate-pin" => "Certificate pin",
        "public-key-pin" => "Public key pin",
        "insecure" => "Unverified TLS",
        _ => "TLS",
    }
}

fn is_expired(expires_at_ms: i64) -> bool {
    #[cfg(target_arch = "wasm32")]
    let now = js_sys::Date::now() as i64;
    #[cfg(not(target_arch = "wasm32"))]
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default();
    expires_at_ms <= now
}
