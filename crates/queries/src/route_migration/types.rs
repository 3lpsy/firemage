use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RouteMigrationKind {
    Vm,
    Policy,
    Mount,
    Trust,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteMigrationRow {
    pub kind: RouteMigrationKind,
    pub id: String,
    pub owner: String,
    pub before: String,
    pub after: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteMigrationProxy {
    pub id: String,
    pub owner: String,
    pub input: firemage_wire::UpstreamProxyInput,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteMigrationSnapshot {
    pub id: String,
    pub owner: String,
    pub sha256: String,
    pub manifest: String,
    pub policy: firemage_wire::EgressPolicy,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteMigrationChanges {
    pub proxies: Vec<RouteMigrationProxy>,
    pub rows: Vec<RouteMigrationRow>,
    pub snapshots: Vec<RouteMigrationSnapshot>,
}
