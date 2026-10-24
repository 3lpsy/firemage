use crate::{endpoints::values, proxy_details::ProxyDetails};
use dioxus::prelude::*;
use firemage_webui_provider_api::text;
use serde_json::Value;

#[component]
pub(crate) fn Proxy(value: Value) -> Element {
    let proxy = text(&value, "proxy_url");
    if proxy.is_empty() {
        return rsx! { p { class: "small muted", "No HTTP proxy configured." } };
    }
    rsx! {
        ProxyDetails {
            endpoints: values(&value, "proxy_endpoints", "proxy_url"),
            help_title: "Set up the HTTP proxy",
            help: rsx! {
                p { "OCI guests load /firemage/input/firemage/environment.sh automatically. For custom images, source the script and install /firemage/input/firemage/ca.pem in the operating system or application trust store. Set HTTP_PROXY and HTTPS_PROXY to the same HTTP proxy URL." }
                p { "Applications must use the proxy. Firemage decrypts HTTPS CONNECT requests to apply path, method and credential rules. Direct connections remain blocked; certificate-pinned clients may need application-specific trust configuration." }
                p { "Policy and listener changes apply immediately. Guest environment variables update on the next boot." }
            },
            facts: rsx! {
                dt { "Guest CA" } dd { code { "/firemage/input/firemage/ca.pem" } }
                if let Some(fingerprint) = value["ca_fingerprint"].as_str() {
                    dt { "CA SHA-256" } dd { code { class: "egress-fingerprint", "{fingerprint}" } }
                }
            },
            environment_id: "vm-proxy-environment",
            environment: format!("export HTTP_PROXY={proxy}\nexport HTTPS_PROXY={proxy}\nexport http_proxy=$HTTP_PROXY\nexport https_proxy=$HTTPS_PROXY"),
            actions: rsx! { a { class: "button", href: "/v1/egress/ca", download: "firemage-ca.pem", "Download guest CA" } },
        }
    }
}
