mod key;
mod vault;
pub use vault::*;
#[cfg(test)]
mod tests;

mod managed;
pub use managed::SealedIdentityMaterial;

mod remote_cache;
mod remote_resolution;
mod remote_transport;
mod resolution;
mod resolution_context;
pub use remote_transport::{VaultHttpTransport, VaultRequest, VaultTransport};

type CheckResults =
    std::collections::BTreeMap<(String, String), (i64, String, firemage_wire::SecretCheck)>;

pub(crate) struct RemoteState {
    transport: Option<std::sync::Arc<dyn VaultTransport>>,
    dns_delegations: Vec<firemage_wire::OutboundDnsDelegation>,
    cache: remote_cache::RemoteCache,
    slots: tokio::sync::Semaphore,
    checks: tokio::sync::Mutex<CheckResults>,
}
impl Default for RemoteState {
    fn default() -> Self {
        Self {
            transport: None,
            dns_delegations: Vec::new(),
            cache: Default::default(),
            slots: tokio::sync::Semaphore::new(8),
            checks: Default::default(),
        }
    }
}

#[cfg(test)]
#[path = "tests/remote_tests.rs"]
mod remote_tests;
