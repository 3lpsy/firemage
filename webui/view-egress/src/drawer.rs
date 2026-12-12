use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Notice, Status};
use firemage_webui_component_layout::{CatalogDelete, CatalogDrawer};
use firemage_webui_provider_api::{get, request, text};
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn Drawer(
    kind: &'static str,
    id: String,
    onclose: EventHandler<()>,
    onedit: EventHandler<Value>,
    onchanged: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let mut detail = use_resource(move || {
        let id = id.clone();
        async move { get(&format!("/v1/egress/{kind}/{id}")).await }
    });
    let mut deleting = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5000).await;
            if !detail.pending() {
                detail.restart();
            }
        }
    });
    let title = detail
        .read()
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map(|value| text(value, "alias"))
        .unwrap_or_else(|| {
            if kind == "proxies" {
                "Upstream proxy".into()
            } else {
                "Egress policy".into()
            }
        });
    rsx! {
        CatalogDrawer { title, label: "Egress details", close_label: "Close egress details", onclose,
            match detail.read().as_ref() {
                Some(Ok(value)) => {
                    let value = value.clone();
                    let count = if kind == "proxies" { crate::catalog_model::usage(&value, "policy") + crate::catalog_model::usage(&value, "server_trust") } else { crate::catalog_model::usage(&value, "vm") };
                    let edit_value = value.clone();
                    let delete_value = value.clone();
                    rsx! {
                        Notice { message: error() }
                        if auth.is_admin() {
                            div { class: "actions",
                                button { class: "primary", onclick: move |_| onedit.call(edit_value.clone()), if kind == "proxies" { "Edit proxy" } else { "Edit policy" } }
                                // Duplicate opens the create page prefilled from this policy.
                                if kind == "policies" { button { onclick: { let id = text(&value, "id"); move |_| crate::catalog::navigate(&format!("policies/{id}/duplicate")) }, "Duplicate" } }
                            }
                        }
                        dl { class: "key-values",
                            dt { "Alias" } dd { "{text(&value,\"alias\")}" }
                            dt { "Revision" } dd { "{value[\"revision\"]}" }
                            dt { "Owner" } dd { class: "mono small", "{text(&value,\"owner_id\")}" }
                        }
                        if kind == "proxies" { ProxyDetails { value: value.clone() } }
                        else { PolicyDetails { key: r#"policy-details-{value["revision"]}"#, value: value.clone() } }
                        h3 { "Associated VMs ({crate::catalog_model::usage(&value,\"vm\")})" }
                        for vm in value["vms"].as_array().into_iter().flatten() {
                            div { class: "catalog-reference-row",
                                Link { to: format!("/vms/{}", text(vm, "id")), "{crate::catalog_model::vm_label(vm)}" }
                                Status { value: text(vm,"state") }
                                if let Some(message) = vm["error"].as_str() { span { class: "small", role: "alert", "{message}" } }
                            }
                        }
                        if crate::catalog_model::usage(&value,"vm") == 0 { p { class: "small muted", "No VMs use this resource." } }
                        if auth.is_admin() {
                            CatalogDelete { label: if kind == "proxies" { "Delete proxy" } else { "Delete policy" }, disabled: count > 0 || busy(),
                                note: match (count, kind) {
                                    (0, _) => String::new(),
                                    (_, "proxies") => format!("Used by {count} policies or server trust entries. Reassign those references before deleting."),
                                    _ => format!("Used by {count} VMs, including inactive VMs. Reassign them before deleting."),
                                },
                                ondelete: move |_| deleting.set(true),
                            }
                        }
                        if deleting() { Confirm { title: "Delete egress resource", description: format!("Delete {}? This cannot be undone.",text(&value,"alias")), label: "Delete",
                            onclose: move |_| deleting.set(false), onconfirm: move |_| {
                                if busy() { return; } busy.set(true); deleting.set(false);
                                let path = format!("/v1/egress/{kind}/{}",text(&delete_value,"id"));
                                spawn(async move { match request("DELETE",&path,None,&auth.csrf()).await { Ok(_) => { onchanged.call(()); onclose.call(()); }, Err(message) => error.set(message) }; busy.set(false); });
                            }
                        } }
                    }
                },
                Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                None => rsx! { p { "Loading details…" } },
            }
        }
    }
}

#[component]
fn PolicyDetails(value: Value) -> Element {
    let policy = &value["policy"];
    let upstreams = use_resource(|| async { get("/v1/egress/proxies").await });
    let proxies = upstreams
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .map(crate::catalog_model::rows)
        .unwrap_or_default();
    rsx! {
        dl { class: "key-values",
            dt { "HTTP proxy" } dd { if policy["http"].is_object() { "Enabled" } else { "Disabled" } }
        }
        if let Some(Err(message)) = upstreams.read().as_ref() { Notice { message: message.clone() } }
        h3 { "HTTP rules" }
        for rule in policy["http"]["rules"].as_array().into_iter().flatten() {
            div { class: "egress-rule-summary",
                strong { if crate::model::is_deny(rule) { "deny " } "{crate::model::rule_target(rule)}" }
                p { class: "small", if crate::model::string(rule,"methods").is_empty() { "all methods" } else { "{crate::model::string(rule,\"methods\")}" } " · {text(rule,\"path_prefix\")}" if rule["timeout_secs"].is_number() { " · timeout {text(rule,\"timeout_secs\")} s" } }
                if !crate::model::is_deny(rule) { p { class: "small purple", "Upstream: {crate::catalog_model::route_label(rule, &proxies)}" } }
                // Manifests author these two; the inspector shows them and the editor keeps them.
                if rule["clients"].as_array().is_some_and(|labels| !labels.is_empty()) { p { class: "small muted", "Client labels: {crate::model::string(rule,\"clients\")}" } }
                if rule["rewrite_host"].is_string() { p { class: "small muted", "Connects to {text(rule,\"rewrite_host\")}" } }
                if rule["websocket"].is_object() { span { class: "small purple", "WebSockets · idle {rule[\"websocket\"][\"idle_timeout_secs\"]} s" } }
                for (name,source) in rule["headers"].as_object().into_iter().flatten() {
                    p { class: "small muted", "{name}: " if source["secret"].is_string() { "secret {text(source,\"secret\")}" } else { "configured value" } }
                }
                if rule["signing"].is_object() { p { class: "small muted", "Signing: {text(&rule[\"signing\"],\"kind\")}" } }
            }
        }
        p { class: "small muted", "All unmatched destinations are denied." }
        h3 { "SOCKS destinations" }
        for rule in policy["socks"].as_array().into_iter().flatten() {
            p { class: "small", "{text(rule,\"action\")} · {text(rule,\"transport\")} · " {crate::socks_summary::destination(rule)} " · {rule[\"ports\"][\"first\"]} to {rule[\"ports\"][\"last\"]}" }
            if !crate::model::is_deny(rule) { p { class: "small purple", "Connection: {crate::catalog_model::route_label(rule, &proxies)}" } }
        }
        if policy["socks"].as_array().is_none_or(Vec::is_empty) { p { class: "small muted", "None" } }
        h3 { "TCP tunnels" }
        for tunnel in policy["tunnels"].as_array().into_iter().flatten() { p { class: "small", "{text(tunnel,\"name\")}: {tunnel[\"listen_port\"]} → {crate::model::destination_label(tunnel)}" } p { class: "small purple", "Upstream: {crate::catalog_model::route_label(tunnel, &proxies)}" } }
        if policy["tunnels"].as_array().is_none_or(Vec::is_empty) { p { class: "small muted", "None" } }
    }
}

#[component]
fn ProxyDetails(value: Value) -> Element {
    rsx! {
        dl { class: "key-values",
            dt { "Destination DNS" } dd { if value["proxy"]["dns"] == "proxy" { "Proxy" } else { "Server" } }
            dt { "UDP opt-in" } dd { if value["proxy"]["udp"].is_object() { "Enabled" } else { "Disabled" } }
            dt { "Endpoint" } dd { "{text(&value[\"proxy\"],\"url\")}" }
            dt { "Username" } dd { if value["proxy"]["username"]["secret"].is_string() { "Secret: {text(&value[\"proxy\"][\"username\"],\"secret\")}" } else { "{text(&value[\"proxy\"],\"username\")}" } }
            dt { "Password" } dd { if value["proxy"]["password"]["secret"].is_string() { "Secret: {text(&value[\"proxy\"][\"password\"],\"secret\")}" } else if value["proxy"]["password"].is_null() { "Not configured" } else { "Configured" } }
            dt { "Custom CA" } dd { if value["ca_secret"].is_string() { "Secret: {text(&value,\"ca_secret\")}" } else if value["proxy"]["ca_pem"].is_string() { "Configured certificates" } else { "System trust" } }
        }
        if crate::catalog_model::usage(&value,"server_trust") > 0 {
            h3 { "Server trust using this proxy" }
            for trust in value["server_trusts"].as_array().into_iter().flatten() {
                div { class: "catalog-reference-row", Link { to: format!("/credentials/trust/{}", text(trust, "id")), "{text(trust,\"alias\")}" } }
            }
        }
        crate::proxy_fields::UdpCapability { value: value["udp_capability"].clone() }
        h3 { "Policies using this proxy" }
        for policy in value["policies"].as_array().into_iter().flatten() {
            div { class: "catalog-reference-row", Link { to: format!("/egress/policies/{}", text(policy, "id")), "{text(policy,\"alias\")}" } }
        }
        if crate::catalog_model::usage(&value,"policy") == 0 { p { class: "small muted", "No policies use this proxy." } }
    }
}
