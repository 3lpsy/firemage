use firemage_svcmap::*;
use serde_json::{Value, json};

pub(crate) use crate::form_types::{IdentityForm, RouteForm};
#[derive(Clone, Debug, PartialEq)]
pub struct ServiceForm {
    pub alias: String,
    pub enabled: bool,
    pub mode: String,
    pub address: String,
    pub port: String,
    pub identities: Vec<IdentityForm>,
    pub alpn: String,
    pub routes: Vec<RouteForm>,
    pub monitoring: bool,
    pub limits: Value,
}
impl ServiceForm {
    pub fn new(row: &Value) -> Self {
        let value = &row["definition"];
        let listener = &value["listener"];
        let mode = if listener["mode"] == "http" && listener["tls"].is_object() {
            "https"
        } else {
            listener["mode"].as_str().unwrap_or("tcp")
        };
        let routes = value["routes"]
            .as_array()
            .map(|routes| {
                routes
                    .iter()
                    .map(|route| {
                        let backend = &route["backend"];
                        let trust = &backend["trust"];
                        RouteForm {
                            id: string(route, "id"),
                            name: string(route, "name"),
                            hostnames: list_text(&route["hostnames"]),
                            guest_port: route["guest_port"].as_u64().unwrap_or(3000).to_string(),
                            guest_family: route["guest_family"].as_str().unwrap_or("auto").into(),
                            vm_id: row["attachments"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find(|binding| binding["route_id"] == route["id"])
                                .map(|binding| string(binding, "vm_id"))
                                .unwrap_or_default(),
                            transport: if backend["mode"] == "tls" {
                                trust["mode"].as_str().unwrap_or("system").into()
                            } else {
                                "plain".into()
                            },
                            server_name: string(backend, "server_name"),
                            ca: string(&trust["certificate"], "secret"),
                            pin: string(trust, "sha256"),
                            websocket: route["websocket"].as_bool().unwrap_or(false),
                        }
                    })
                    .collect()
            })
            .unwrap_or_else(|| vec![RouteForm::default()]);
        let identities = listener["tls"]["identities"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| IdentityForm {
                        hostnames: list_text(&row["hostnames"]),
                        certificate: string(&row["certificate"], "secret"),
                        private_key: string(&row["private_key"], "secret"),
                    })
                    .collect()
            })
            .unwrap_or_else(|| vec![IdentityForm::default()]);
        Self {
            alias: string(value, "alias"),
            enabled: value["enabled"].as_bool().unwrap_or(false),
            mode: mode.into(),
            address: listener["bind"]["address"]
                .as_str()
                .unwrap_or("127.0.0.1")
                .into(),
            port: listener["bind"]["port"]
                .as_u64()
                .unwrap_or(8080)
                .to_string(),
            identities,
            alpn: list_text(&listener["alpn"]),
            routes,
            monitoring: value["monitoring"] == "metadata",
            limits: if value["limits"].is_object() {
                value["limits"].clone()
            } else {
                serde_json::to_value(ServiceLimits::default()).unwrap_or_default()
            },
        }
    }
    pub fn is_hostname_routed(&self) -> bool {
        !matches!(self.mode.as_str(), "tcp" | "udp")
    }
    pub fn is_tls_frontend(&self) -> bool {
        matches!(self.mode.as_str(), "https" | "tls-stream")
    }
    pub fn is_backend_tls_available(&self) -> bool {
        !matches!(self.mode.as_str(), "udp" | "tls-passthrough")
    }
    pub fn definition(&self) -> Result<ServiceMapDefinition, String> {
        let bind = ServiceBind {
            address: self
                .address
                .parse()
                .map_err(|_| "Bind address must be an IP address")?,
            port: port(&self.port)?,
        };
        let tls = || ServiceFrontendTls {
            identities: self
                .identities
                .iter()
                .map(|identity| ServiceTlsIdentity {
                    hostnames: split(&identity.hostnames),
                    certificate: ServiceSecretRef {
                        secret: identity.certificate.clone(),
                    },
                    private_key: ServiceSecretRef {
                        secret: identity.private_key.clone(),
                    },
                })
                .collect(),
        };
        let listener = match self.mode.as_str() {
            "tcp" => ServiceListener::Tcp { bind },
            "udp" => ServiceListener::Udp { bind },
            "tls-passthrough" => ServiceListener::TlsPassthrough { bind },
            "tls-stream" => ServiceListener::TlsStream {
                bind,
                tls: tls(),
                alpn: split(&self.alpn),
            },
            "http" => ServiceListener::Http { bind, tls: None },
            "https" => ServiceListener::Http {
                bind,
                tls: Some(tls()),
            },
            _ => return Err("Choose a supported protocol".into()),
        };
        let routes = self
            .routes
            .iter()
            .map(|route| {
                let backend = if route.transport == "plain" || !self.is_backend_tls_available() {
                    ServiceBackend::Plain
                } else {
                    let trust = match route.transport.as_str() {
                        "system" => ServiceTlsTrust::System,
                        "ca" => ServiceTlsTrust::Ca {
                            certificate: ServiceSecretRef {
                                secret: route.ca.clone(),
                            },
                        },
                        "certificate-pin" => ServiceTlsTrust::CertificatePin {
                            sha256: route.pin.clone(),
                        },
                        "public-key-pin" => ServiceTlsTrust::PublicKeyPin {
                            sha256: route.pin.clone(),
                        },
                        "insecure" => ServiceTlsTrust::Insecure,
                        _ => return Err("Choose a supported guest TLS mode".into()),
                    };
                    ServiceBackend::Tls {
                        server_name: route.server_name.clone(),
                        trust,
                    }
                };
                Ok(ServiceRoute {
                    id: route.id.clone(),
                    name: route.name.clone(),
                    hostnames: if self.is_hostname_routed() {
                        split(&route.hostnames)
                    } else {
                        vec![]
                    },
                    guest_port: port(&route.guest_port)?,
                    guest_family: serde_json::from_value(json!(route.guest_family)).map_err(
                        |_| {
                            "Choose Automatic, IPv4 or IPv6 for the guest address family".to_owned()
                        },
                    )?,
                    backend,
                    websocket: matches!(self.mode.as_str(), "http" | "https") && route.websocket,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut definition = ServiceMapDefinition {
            alias: self.alias.clone(),
            enabled: self.enabled,
            listener,
            routes,
            monitoring: if self.monitoring {
                ServiceMonitoring::Metadata
            } else {
                ServiceMonitoring::Off
            },
            limits: serde_json::from_value(self.limits.clone())
                .map_err(|error| error.to_string())?,
        };
        definition.normalize()?;
        Ok(definition)
    }
    pub fn bindings(&self) -> Value {
        Value::Array(
            self.routes
                .iter()
                .filter(|route| !route.vm_id.is_empty())
                .map(|route| json!({"route_id":route.id,"vm_id":route.vm_id}))
                .collect(),
        )
    }
}
fn port(value: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .ok_or_else(|| "Ports must be between 1 and 65535".into())
}
pub(crate) fn string(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().into()
}
pub(crate) fn split(value: &str) -> Vec<String> {
    value
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}
fn list_text(value: &Value) -> String {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}
