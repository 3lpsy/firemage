use crate::{controls::Input, form::ServiceForm, names::StoredNames, sections::PROTOCOLS};
use dioxus::prelude::*;
use firemage_webui_component_controls::AliasHint;

#[component]
pub fn ListenerFields(mut form: Signal<ServiceForm>, names: StoredNames) -> Element {
    rsx! {
        label{class:"switch-row",span{"Enabled"}input{id:"service-enabled",class:"toggle-switch",r#type:"checkbox",role:"switch",checked:form().enabled,onchange:move|event|form.write().enabled=event.checked()}}
        div{class:"service-listener-fields",
            Input{id:"service-name",label:"Name",value:form().alias,onchange:move|value|form.write().alias=value}
            Input{id:"service-address",label:"Bind address",value:form().address,placeholder:"127.0.0.1",onchange:move|value|form.write().address=value}
            Input{id:"service-port",label:"Port",value:form().port,number:true,onchange:move|value|form.write().port=value}
        }
        AliasHint{kind:"service map name",value:form().alias,previous:names.alias}
        label{class:"field",r#for:"service-protocol",span{"Protocol"}select{id:"service-protocol",value:form().mode,onchange:move|event|form.write().mode=event.value(),
            for (value,label) in PROTOCOLS {option{value,selected:form().mode==value,"{label}"}}
        }}
        p{class:"small muted","Loopback is local to the Firemage host. Other addresses and privileged ports require host permission."}
        if form().address.parse::<std::net::Ipv6Addr>().is_ok() {p{class:"small muted","This listener accepts IPv6 connections. Add a separate service map for an IPv4 listener."}}
        if !form().is_hostname_routed() && form().routes.len()>1 {p{class:"notice error",role:"alert","Raw TCP and UDP support one route. Remove the extra routes before saving."}}
        if form().mode=="tls-stream" {Input{id:"service-alpn",label:"ALPN protocols (optional, comma separated)",value:form().alpn,onchange:move|value|form.write().alpn=value}}
        if form().mode=="tls-passthrough" {p{class:"small muted","The guest terminates TLS. Missing or unknown SNI is rejected."}}
    }
}
#[component]
pub fn MonitoringFields(mut form: Signal<ServiceForm>) -> Element {
    rsx! {
        label{class:"switch-row",span{strong{"Traffic monitoring"}}input{id:"service-monitoring-enabled",class:"toggle-switch",r#type:"checkbox",role:"switch",checked:form().monitoring,onchange:move|event|form.write().monitoring=event.checked()}}
        p{class:"small muted",if form().monitoring{"Records connection metadata and traffic totals. No request bodies, credentials or WebSocket messages."}else{"Off. Enable to record connection metadata and traffic totals."}}
    }
}
#[component]
pub fn LimitFields(mut form: Signal<ServiceForm>) -> Element {
    rsx! {
        div{class:"service-limit-grid",
            for (key,label) in [("max_connections","Connections"),("max_connections_per_client","Connections per client"),("max_pending_connects","Pending connections"),("connect_timeout_secs","Connect timeout (seconds)"),("handshake_timeout_secs","Handshake timeout (seconds)"),("idle_timeout_secs","Idle timeout (seconds)"),("max_bytes_per_second","Bytes per second"),("max_header_bytes","HTTP header bytes"),("max_udp_associations","UDP associations"),("udp_idle_timeout_secs","UDP idle timeout (seconds)"),("max_udp_datagram_bytes","UDP datagram bytes"),("udp_amplification_ratio","UDP response ratio")] {
                label{class:"field",r#for:"service-limit-{key}",span{"{label}"}input{id:"service-limit-{key}",r#type:"number",min:"1",value:form().limits[key].as_u64().unwrap_or_default().to_string(),oninput:move|event|form.write().limits[key]=event.value().parse::<u64>().map(Into::into).unwrap_or(serde_json::Value::Null)}}
            }
        }
    }
}
