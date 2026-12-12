pub use firemage_svcmap::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CatalogServiceMap {
    pub id: String,
    pub owner_id: String,
    pub revision: u64,
    pub definition: ServiceMapDefinition,
    pub attachments: Vec<ServiceVmReference>,
    pub status: ServiceMapStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceMapUpdate {
    #[serde(default)]
    pub bindings: Option<Vec<ServiceBinding>>,
    pub revision: u64,
    pub definition: ServiceMapDefinition,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceVmReference {
    pub vm_id: String,
    pub route_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceState {
    #[default]
    Disabled,
    Waiting,
    Ready,
    Degraded,
    Error,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ServiceMapStatus {
    pub state: ServiceState,
    pub routes: Vec<ServiceRouteStatus>,
    pub certificates: Vec<ServiceCertificateStatus>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceRouteStatus {
    pub route_id: String,
    pub vm_id: Option<String>,
    pub run_id: Option<String>,
    pub generation: Option<u64>,
    pub state: ServiceState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceCertificateStatus {
    pub hostnames: Vec<String>,
    pub expires_at_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceAttachments {
    pub services: Vec<ServiceAttachment>,
    pub expected: Option<Vec<ServiceAttachment>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigServiceAttachment {
    pub name: String,
    pub route: String,
}

impl ConfigServiceAttachment {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        crate::ensure_asset_alias(&self.name)?;
        crate::ensure_name(&self.route)
    }
}

pub fn validate_service_attachments(services: &[ServiceAttachment]) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(services.len() <= 32, "at most 32 service routes per VM");
    let mut seen = std::collections::BTreeSet::new();
    for attachment in services {
        crate::ensure_asset_id(&attachment.service_map_id)?;
        crate::ensure_asset_id(&attachment.route_id)?;
        firemage_errors::ensure_valid!(
            seen.insert((&attachment.service_map_id, &attachment.route_id)),
            "duplicate service route attachment"
        );
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceBinding {
    pub route_id: String,
    pub vm_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceMapCreate {
    pub definition: ServiceMapDefinition,
    #[serde(default)]
    pub bindings: Vec<ServiceBinding>,
}
