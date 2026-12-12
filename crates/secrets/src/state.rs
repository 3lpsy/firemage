use super::*;

pub(crate) type CheckResults =
    std::collections::BTreeMap<(String, String), (i64, String, firemage_wire::SecretCheck)>;

pub(crate) struct RemoteState {
    pub(crate) transport: Option<std::sync::Arc<dyn VaultTransport>>,
    pub(crate) dns_delegations: Vec<firemage_wire::OutboundDnsDelegation>,
    pub(crate) cache: remote_cache::RemoteCache,
    pub(crate) slots: tokio::sync::Semaphore,
    pub(crate) checks: tokio::sync::Mutex<CheckResults>,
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
