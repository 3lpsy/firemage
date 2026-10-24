use super::{jail::JailFacts, network::NetworkFacts, storage::StorageFacts, vmm::VmmFacts};
use crate::{Check, Scope};
use firemage_config::Server;

/// Host state every gate rule reads. Parts outside the scope are never gathered, so an
/// out-of-scope probe never runs.
#[derive(Clone, Debug)]
pub struct Facts {
    pub vmm: VmmFacts,
    pub jail: Option<JailFacts>,
    pub network: Option<NetworkFacts>,
    pub storage: StorageFacts,
}

impl Facts {
    pub fn gather(config: &Server, scope: &Scope) -> Self {
        Self {
            vmm: VmmFacts::gather(config),
            jail: scope.jailed.then(|| JailFacts::gather(config)),
            network: scope
                .network
                .then(|| NetworkFacts::gather(scope.managed_network)),
            storage: StorageFacts::gather(config, scope),
        }
    }
}

/// Pure: one row per gate check for `scope`, with ok and skip rows.
pub fn rules(facts: &Facts, config: &Server, scope: &Scope) -> Vec<Check> {
    let mut checks = super::vmm::rules(&facts.vmm, config, scope);
    checks.extend(super::jail::rules(facts.jail.as_ref(), config, scope));
    checks.extend(super::network::rules(facts.network.as_ref(), scope));
    checks.extend(super::storage::rules(&facts.storage, config, scope));
    checks
}

/// Gathers the facts for `scope` and applies the gate rules.
pub fn checks(config: &Server, scope: &Scope) -> Vec<Check> {
    rules(&Facts::gather(config, scope), config, scope)
}
