use crate::{fields, model};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Editor, Icon, SectionHeading};
use firemage_webui_component_layout::{FormSection, SectionSpec};

pub const IDENTITY: SectionSpec = SectionSpec::open("policy-section-identity", "Identity");
pub const HTTP: SectionSpec = SectionSpec::open("policy-section-http", "HTTP rules");
pub const TUNNELS: SectionSpec = SectionSpec::closed("policy-section-tunnels", "TCP tunnels");
pub const SOCKS: SectionSpec =
    SectionSpec::closed("policy-section-socks", "SOCKS destination rules");
pub const TLS: SectionSpec = SectionSpec::closed("policy-section-tls", "Destination TLS");
pub const SECTIONS: &[SectionSpec] = &[IDENTITY, HTTP, SOCKS, TUNNELS, TLS];

#[component]
pub fn HttpSection(draft: Signal<model::Draft>) -> Element {
    rsx! { ProtocolSection { draft } }
}

#[component]
pub fn SocksSection(draft: Signal<model::Draft>) -> Element {
    rsx! { ProtocolSection { draft, socks: true } }
}

#[component]
fn ProtocolSection(mut draft: Signal<model::Draft>, #[props(default)] socks: bool) -> Element {
    let enabled = if socks {
        draft.read().socks_enabled
    } else {
        draft.read().http
    };
    let rules = if socks {
        draft.read().socks.len()
    } else {
        draft.read().rules.len()
    };
    let protocol = if socks { "SOCKS" } else { "HTTP" };
    let id = if socks {
        "egress-socks-enabled"
    } else {
        "egress-http-enabled"
    };
    let help = if socks {
        "SOCKS allows destination connections. HTTP paths, methods and headers cannot be checked inside them. Explicit denies win across all attached policies. Allow rules enable the VM listener for their TCP or UDP transports. Guest environment variables update on the next boot."
    } else {
        "Deny rules take precedence. The first matching allow rule selects the upstream. Hosts and methods accept * wildcards (*.example.com, P*). A rule covers HTTP and HTTPS unless narrowed; HTTPS is inspected using the Firemage CA. Empty destination CIDRs allow public IPs only, or let an upstream proxy resolve the name."
    };
    rsx! {
        FormSection { spec: if socks { SOCKS } else { HTTP }, summary: format!("{rules} rules"),
            actions: rsx! {
                label { class: "switch-row egress-protocol-toggle", r#for: id,
                    span { if enabled { "Enabled" } else { "Disabled" } }
                    input { id, class: "toggle-switch", r#type: "checkbox", role: "switch",
                        "aria-label": "Enable {protocol} proxy", checked: enabled,
                        onchange: move |event| { if socks { draft.write().socks_enabled = event.checked(); } else { draft.write().http = event.checked(); } }
                    }
                }
            },
            if enabled {
                SectionHeading { title: "Rules", help_title: "{protocol} rules", help: rsx! { p { "{help}" } },
                    button { r#type: "button", "aria-label": "Add {protocol} rule", onclick: move |_| {
                        if socks { draft.write().socks.push(crate::socks_rules::new_rule()); }
                        else { draft.write().rules.push(model::new_rule()); }
                    }, Icon { name: "plus", size: 14 } "Add rule" }
                }
                if socks { crate::socks_rules::SocksRules { draft } } else { fields::HttpRules { draft } }
                if rules == 0 { p { class: "small muted", "No {protocol} destinations are allowed." } }
            } else { p { class: "small muted", "{protocol} proxy is disabled. Rules stay in this draft." } }
        }
    }
}

#[component]
pub fn Tunnels(mut draft: Signal<model::Draft>) -> Element {
    rsx! {
        SectionHeading { title: "Tunnels", help: rsx! { p { "Map a gateway port to a TCP destination or an approved host Unix socket. Guest clients use gateway:port." } },
            button { r#type: "button", onclick: move |_| draft.write().tunnels.push(model::new_tunnel()), "+ Add TCP tunnel" }
        }
        crate::tunnels::Tunnels { draft }
        if draft.read().tunnels.is_empty() { p { class: "small muted", "No TCP tunnels configured." } }
    }
}

#[component]
pub fn Tls(ca: Signal<String>) -> Element {
    rsx! {
        Editor { label: "Destination CA certificates (optional PEM)", id: "policy-destination-ca", value: ca, rows: 6 }
        p { class: "small muted", "Adds trust for the allowed HTTP destinations. Proxy server trust is configured on the upstream proxy." }
    }
}
