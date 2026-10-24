use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UnixTunnelGrants(pub Vec<firemage_unix_tunnel::Grant>);
impl std::ops::Deref for UnixTunnelGrants {
    type Target = [firemage_unix_tunnel::Grant];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
pub(crate) fn parse(value: &str) -> Result<UnixTunnelGrants, String> {
    let grants: UnixTunnelGrants = serde_json::from_str(value)
        .map_err(|_| "unix-tunnel-grants requires a JSON array of host grants".to_owned())?;
    firemage_unix_tunnel::validate_grants(&grants).map_err(|e| e.to_string())?;
    Ok(grants)
}

impl crate::Server {
    /// Identities a discovered socket peer may never be: the service-map worker and the
    /// jailer range. Connector identities are refused per endpoint.
    pub fn reserved_peers(&self) -> firemage_unix_tunnel::ReservedPeers {
        let mut reserved = firemage_unix_tunnel::ReservedPeers::default();
        if let Some(uid) = self.service_map_policy().worker_uid {
            reserved = reserved.uid(uid);
        }
        if let (Some(base), Some(count)) = (self.jailer_uid_base, self.jailer_uid_count) {
            reserved = reserved.range(base, count);
        }
        reserved
    }
}
