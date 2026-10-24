#[path = "services/socks.rs"]
mod socks;
pub use socks::set_socks_udp_connection;
#[path = "services/grants.rs"]
mod grants;
pub use grants::{
    grant_service_connection, revoke_service_connection, revoke_socks_udp_connection,
};
#[path = "services/brokers.rs"]
mod brokers;
#[path = "services/guard_replacement.rs"]
mod guard_replacement;
#[path = "services/refresh.rs"]
mod refresh;
pub use brokers::replace_broker_ports;
#[cfg(test)]
pub(crate) use brokers::replace_broker_ports_locked;
pub(crate) use guard_replacement::replacement_guard_rules;
use refresh::refresh_locked;
pub use refresh::refresh_service_connections;
#[path = "services/counters.rs"]
mod counters;
#[path = "services/render.rs"]
mod rendering;
use crate::RulesReplacement;
pub(crate) use counters::{bank_counters, counter_offset, is_monitored};
pub(crate) use rendering::render;
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceTransport {
    Tcp,
    Udp,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceConnectionGrant {
    pub family: firemage_network_types::AddressFamily,
    pub transport: ServiceTransport,
    pub gateway_port: u16,
    pub guest_port: u16,
    pub socket_mark: u32,
}
#[derive(Clone)]
struct State {
    context: RulesReplacement,
    grants: BTreeMap<String, ServiceConnectionGrant>,
    broker_ports: Vec<u16>,
    counters: BTreeMap<String, crate::Counter>,
}
impl State {
    fn new(context: &RulesReplacement) -> Self {
        Self {
            context: context.clone(),
            grants: BTreeMap::new(),
            broker_ports: Vec::new(),
            counters: BTreeMap::new(),
        }
    }
}
fn states() -> &'static Mutex<BTreeMap<String, State>> {
    static STATES: OnceLock<Mutex<BTreeMap<String, State>>> = OnceLock::new();
    STATES.get_or_init(Default::default)
}
pub(crate) fn network_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    &LOCK
}
pub(crate) fn remember(update: &RulesReplacement) {
    let mut states = states().lock().expect("service network state");
    states
        .entry(update.id.clone())
        .and_modify(|state| state.context = update.clone())
        .or_insert_with(|| State::new(update));
}
// Verified readmission restores cold state without replacing the live filter configuration.
pub(crate) fn restore_context(update: &RulesReplacement) {
    states()
        .lock()
        .expect("service network state")
        .entry(update.id.clone())
        .or_insert_with(|| State::new(update));
}
pub(crate) fn ensure_context(update: &RulesReplacement) -> anyhow::Result<()> {
    let states = states().lock().expect("service network state");
    if let Some(state) = states
        .get(&update.id)
        .filter(|state| !state.grants.is_empty() || !state.broker_ports.is_empty())
    {
        anyhow::ensure!(
            state
                .broker_ports
                .iter()
                .all(|port| !update.ports.contains(port)),
            "egress listener conflicts with internal broker port"
        );
        anyhow::ensure!(
            state.context.network.is_same_topology(&update.network)
                && state.context.attachment.addresses() == update.attachment.addresses()
                && state.context.attachment.mac()? == update.attachment.mac()?,
            "stop active service connections before changing network identity"
        );
    }
    Ok(())
}
pub(crate) fn forget(id: &str) {
    states().lock().expect("service network state").remove(id);
}

fn elements(state: &State, reverse: bool, ipv6: bool) -> String {
    state
        .grants
        .values()
        .filter(|grant| grant.family.is_ipv6() == ipv6 && grant.guest_port != 0)
        .map(|grant| {
            let protocol = match grant.transport {
                ServiceTransport::Tcp => "tcp",
                ServiceTransport::Udp => "udp",
            };
            let (source, destination) = if reverse {
                (grant.guest_port, grant.gateway_port)
            } else {
                (grant.gateway_port, grant.guest_port)
            };
            format!("{protocol} . {source} . {destination} timeout 30s")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn udp_active(state: &State, ipv6: bool) -> String {
    if state
        .grants
        .values()
        .any(|grant| grant.transport == ServiceTransport::Udp && grant.family.is_ipv6() == ipv6)
    {
        state
            .context
            .network
            .identity(&state.context.attachment)
            .ok()
            .and_then(|identity| identity.for_ipv6(ipv6))
            .map(|pair| format!("{} timeout 30s", pair.guest()))
            .unwrap_or_default()
    } else {
        String::new()
    }
}

pub(crate) fn guard(update: &RulesReplacement) -> anyhow::Result<String> {
    let (grants, ports) = states()
        .lock()
        .expect("service network state")
        .get(&update.id)
        .map(|state| {
            (
                state.grants.values().copied().collect::<Vec<_>>(),
                state.broker_ports.clone(),
            )
        })
        .unwrap_or_default();
    Ok(crate::udp_guard::rules(update, &grants, &ports)?
        + &crate::icmp_guard::rules(update, &grants, &ports)?)
}

#[cfg(test)]
#[path = "services/tests.rs"]
mod tests;

pub(crate) fn marks(id: &str) -> Vec<u32> {
    states()
        .lock()
        .expect("service network state")
        .get(id)
        .map(|state| {
            state
                .grants
                .values()
                .filter_map(|grant| (grant.socket_mark != 0).then_some(grant.socket_mark))
                .collect()
        })
        .unwrap_or_default()
}
