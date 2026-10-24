use crate::{ServiceLimits, ServiceListener, ServiceSecretRef};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceMapDefinition {
    pub alias: String,
    #[serde(default)]
    pub enabled: bool,
    pub listener: ServiceListener,
    pub routes: Vec<ServiceRoute>,
    #[serde(default)]
    pub limits: ServiceLimits,
    #[serde(default)]
    pub monitoring: ServiceMonitoring,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceRoute {
    #[serde(default = "new_route_id")]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hostnames: Vec<String>,
    pub guest_port: u16,
    #[serde(default, skip_serializing_if = "GuestFamily::is_auto")]
    pub guest_family: GuestFamily,
    #[serde(default)]
    pub backend: ServiceBackend,
    #[serde(default)]
    pub websocket: bool,
}
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ServiceBackend {
    #[default]
    Plain,
    Tls {
        server_name: String,
        trust: ServiceTlsTrust,
    },
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ServiceTlsTrust {
    System,
    Ca { certificate: ServiceSecretRef },
    CertificatePin { sha256: String },
    PublicKeyPin { sha256: String },
    Insecure,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceMonitoring {
    #[default]
    Off,
    Metadata,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceAttachment {
    pub service_map_id: String,
    pub route_id: String,
}
impl ServiceAttachment {
    pub fn ensure_valid(&self) -> Result<(), String> {
        for id in [&self.service_map_id, &self.route_id] {
            uuid::Uuid::parse_str(id).map_err(|_| "invalid service reference UUID")?;
        }
        Ok(())
    }
}
impl ServiceMapDefinition {
    pub fn secret_names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        if let Some(tls) = self.listener.tls() {
            for identity in &tls.identities {
                names.extend([
                    identity.certificate.secret.as_str(),
                    identity.private_key.secret.as_str(),
                ]);
            }
        }
        for route in &self.routes {
            if let ServiceBackend::Tls {
                trust: ServiceTlsTrust::Ca { certificate },
                ..
            } = &route.backend
            {
                names.push(&certificate.secret);
            }
        }
        names.sort_unstable();
        names.dedup();
        names
    }
    pub fn is_insecure_backend(&self) -> bool {
        self.routes.iter().any(|route| {
            matches!(
                route.backend,
                ServiceBackend::Tls {
                    trust: ServiceTlsTrust::Insecure,
                    ..
                }
            )
        })
    }
    pub fn route_for_hostname(&self, hostname: &str) -> Option<&ServiceRoute> {
        let hostname = crate::normalize_hostname(hostname).ok()?;
        self.routes
            .iter()
            .find(|route| route.hostnames.contains(&hostname))
    }
}

fn new_route_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GuestFamily {
    #[default]
    Auto,
    Ipv4,
    Ipv6,
}
impl GuestFamily {
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}
