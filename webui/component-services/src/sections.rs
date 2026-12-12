use crate::form::ServiceForm;
use firemage_svcmap::ServiceLimits;
use firemage_webui_component_layout::SectionSpec;

pub const LISTENER: SectionSpec = SectionSpec::open("service-section-listener", "Listener");
pub const TLS: SectionSpec = SectionSpec::open("service-section-tls", "Client TLS");
pub const ROUTES: SectionSpec = SectionSpec::open("service-section-routes", "Routes");
pub const MONITORING: SectionSpec = SectionSpec::open("service-section-monitoring", "Monitoring");
pub const LIMITS: SectionSpec = SectionSpec::closed("service-section-limits", "Connection limits");

/// Listener protocol select values and labels; summaries use the text before " · ".
pub const PROTOCOLS: [(&str, &str); 6] = [
    ("tcp", "Raw TCP"),
    ("udp", "Raw UDP"),
    ("tls-passthrough", "TLS passthrough · SNI routing"),
    ("tls-stream", "TLS termination · stream forwarding"),
    ("http", "HTTP routing"),
    ("https", "HTTPS routing"),
];

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// Index entries and collapsed section summaries; Client TLS exists only for TLS listeners.
impl ServiceForm {
    pub fn sections(&self) -> Vec<SectionSpec> {
        [LISTENER, TLS, ROUTES, MONITORING, LIMITS]
            .into_iter()
            .filter(|spec| *spec != TLS || self.is_tls_frontend())
            .collect()
    }

    /// "HTTPS routing · 127.0.0.1:8443", with "· Disabled" while the listener is off.
    pub fn listener_summary(&self) -> String {
        let protocol = PROTOCOLS
            .iter()
            .find(|(mode, _)| *mode == self.mode)
            .and_then(|(_, label)| label.split(" · ").next())
            .unwrap_or("Unknown protocol");
        let host = firemage_webui_provider_api::authority_host(&self.address);
        let state = if self.enabled { "" } else { " · Disabled" };
        format!("{protocol} · {host}:{}{state}", self.port)
    }

    pub fn tls_summary(&self) -> String {
        count(self.identities.len(), "certificate")
    }

    pub fn routes_summary(&self) -> String {
        count(self.routes.len(), "route")
    }

    pub fn monitoring_summary(&self) -> &'static str {
        if self.monitoring { "Metadata" } else { "Off" }
    }

    pub fn limits_summary(&self) -> &'static str {
        match serde_json::to_value(ServiceLimits::default()) {
            Ok(defaults) if defaults == self.limits => "Defaults",
            _ => "Custom",
        }
    }
}
