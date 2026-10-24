use crate::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServicePortRange {
    pub first: u16,
    pub last: u16,
}
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceBindGrant {
    pub addresses: Vec<ipnet::IpNet>,
    pub ports: Vec<ServicePortRange>,
    pub modes: Vec<ServiceListenerMode>,
    pub owners: Vec<String>,
    pub allow_public: bool,
    pub allow_privileged: bool,
    pub allow_insecure_tls: bool,
    pub allow_udp: bool,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceMapHostPolicy {
    pub enabled: bool,
    pub grants: Vec<ServiceBindGrant>,
    pub max_maps: u32,
    pub max_connections: u32,
    pub max_udp_associations: u32,
    pub limits: ServiceLimits,
    pub record_client_addresses: bool,
    pub worker_limits: ServiceWorkerLimits,
    pub worker_uid: Option<u32>,
    pub worker_gid: Option<u32>,
}
impl Default for ServiceMapHostPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            grants: Vec::new(),
            max_maps: 32,
            max_connections: 1024,
            max_udp_associations: 1024,
            limits: ServiceLimits::default(),
            record_client_addresses: false,
            worker_limits: ServiceWorkerLimits::default(),
            worker_uid: None,
            worker_gid: None,
        }
    }
}
impl ServiceMapHostPolicy {
    pub fn ensure_valid(&self) -> Result<(), String> {
        self.limits.ensure_valid()?;
        self.worker_limits.ensure_valid()?;
        if self.max_maps == 0
            || self.max_maps > 256
            || self.max_connections == 0
            || self.max_connections > 16384
            || self.max_udp_associations == 0
            || self.max_udp_associations > 16384
            || self.grants.len() > 256
            || self.worker_uid == Some(0)
            || self.worker_gid == Some(0)
            || self.worker_uid.is_some() != self.worker_gid.is_some()
        {
            return Err("invalid service host limits or worker identity".into());
        }
        for grant in &self.grants {
            for net in &grant.addresses {
                firemage_network_types::canonical_net(*net).map_err(|error| error.to_string())?;
            }
            if grant.addresses.is_empty()
                || grant.addresses.len() > 64
                || grant.ports.is_empty()
                || grant.ports.len() > 64
                || grant.modes.is_empty()
                || grant.ports.iter().any(|r| r.first == 0 || r.last < r.first)
                || grant.owners.len() > 256
            {
                return Err("invalid service bind grant".into());
            }
        }
        Ok(())
    }
    pub fn ensure_allowed(
        &self,
        owner: &str,
        definition: &ServiceMapDefinition,
    ) -> Result<(), String> {
        self.ensure_valid()?;
        definition.ensure_valid()?;
        definition.limits.ensure_within(&self.limits)?;
        if !self.enabled {
            return Err("service publishing is disabled by host policy".into());
        }
        let bind = definition.listener.bind();
        if !self.grants.iter().any(|grant| {
            (grant.owners.is_empty() || grant.owners.iter().any(|v| v == owner))
                && grant.addresses.iter().any(|range| {
                    firemage_network_types::canonical_net(*range)
                        .is_ok_and(|range| range.contains(&bind.address.to_canonical()))
                })
                && grant
                    .ports
                    .iter()
                    .any(|r| r.first <= bind.port && bind.port <= r.last)
                && grant.modes.contains(&definition.listener.mode())
                && (bind.address.to_canonical().is_loopback() || grant.allow_public)
                && (bind.port >= 1024 || grant.allow_privileged)
                && (!definition.listener.is_udp() || grant.allow_udp)
                && (!definition.is_insecure_backend() || grant.allow_insecure_tls)
        }) {
            return Err("service listener is not allowed by host policy".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceWorkerLimits {
    pub cgroup_parent: Option<String>,
    pub require_cgroup: bool,
    pub memory_mib: u32,
    pub cpu_percent: u32,
    pub pids_max: u32,
}
impl Default for ServiceWorkerLimits {
    fn default() -> Self {
        Self {
            cgroup_parent: None,
            require_cgroup: true,
            memory_mib: 512,
            cpu_percent: 100,
            pids_max: 16,
        }
    }
}
impl ServiceWorkerLimits {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if !(128..=4096).contains(&self.memory_mib)
            || !(1..=1000).contains(&self.cpu_percent)
            || !(4..=64).contains(&self.pids_max)
        {
            return Err("invalid service worker resource limits".into());
        }
        if self.cgroup_parent.as_ref().is_some_and(|p| {
            !p.starts_with("/sys/fs/cgroup/")
                || p.split('/').any(|part| part == ".." || part == ".")
                || p.contains('\0')
        }) {
            return Err("service cgroup parent must be inside /sys/fs/cgroup".into());
        }
        Ok(())
    }
}
