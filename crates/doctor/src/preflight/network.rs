use super::probes::{is_net_admin, is_net_raw, is_root, nft_log_group_probe, on_path};
use crate::{Check, Scope};
use firemage_wire::FindingSeverity::{Fail, Warn};
use std::path::Path;

const IDS: [&str; 8] = [
    "net-admin",
    "network-routing-lock",
    "tun",
    "ip",
    "nft",
    "net-raw",
    "nflog",
    "nft-log-group",
];

/// Host facts the networking rules read; gathered only for networked scopes, since the
/// nflog and nft probes touch the host.
#[derive(Clone, Debug)]
pub struct NetworkFacts {
    pub is_net_admin: bool,
    pub routing_lock: Option<Result<String, String>>,
    pub has_tun: bool,
    pub has_ip: bool,
    pub has_nft: bool,
    pub is_net_raw: bool,
    pub nflog: Result<(), String>,
    pub nft_log_group: Result<(), String>,
}

impl NetworkFacts {
    pub fn gather(managed_network: bool) -> Self {
        Self {
            is_net_admin: is_root() || is_net_admin(),
            routing_lock: managed_network.then(firemage_network::routing_lock_readiness),
            has_tun: Path::new("/dev/net/tun").exists(),
            has_ip: on_path("ip").is_some(),
            has_nft: on_path("nft").is_some(),
            is_net_raw: is_root() || is_net_raw(),
            nflog: firemage_netmon::nflog::probe(),
            nft_log_group: nft_log_group_probe(),
        }
    }
}

/// Network prerequisites, including read-only managed routing lock readiness.
pub fn rules(facts: Option<&NetworkFacts>, scope: &Scope) -> Vec<Check> {
    let Some(facts) = facts.filter(|_| scope.network) else {
        return IDS
            .map(|id| Check::skip(id, "no networked VMs in scope"))
            .into();
    };
    let required = |id: &'static str, is_ready: bool, ok: &str, missing: &str, fix: &str| {
        if is_ready {
            Check::ok(id, ok)
        } else {
            Check::fail(id, missing).with_fix(fix)
        }
    };
    // Monitoring needs raw sockets, nflog and a netdev-family `log group` rule; a host
    // scope only warns since no VM may ever ask for it.
    let severity = if scope.monitoring { Fail } else { Warn };
    let monitoring =
        |id: &'static str, result: Result<(), String>, ok: &str, fix: &str| match result {
            Ok(()) => Check::ok(id, ok),
            Err(error) => Check::finding(id, severity, error).with_fix(fix),
        };
    let routing = if scope.managed_network {
        match facts.routing_lock.as_ref() {
            Some(Ok(message)) => Check::ok("network-routing-lock", message),
            Some(Err(error)) => Check::fail("network-routing-lock", error)
                .with_fix("provision the protected root-owned namespace lock shown in the finding"),
            None => Check::fail(
                "network-routing-lock",
                "managed network routing facts were not collected",
            ),
        }
    } else {
        Check::skip(
            "network-routing-lock",
            "no managed network attachments in scope",
        )
    };
    vec![
        routing,
        required(
            "net-admin",
            facts.is_net_admin,
            "CAP_NET_ADMIN is effective",
            "CAP_NET_ADMIN is required for TAP devices and nftables",
            "run Firemage as root or grant CAP_NET_ADMIN",
        ),
        required(
            "tun",
            facts.has_tun,
            "/dev/net/tun exists",
            "/dev/net/tun is missing",
            "load the tun kernel module",
        ),
        required(
            "ip",
            facts.has_ip,
            "ip is in PATH",
            "ip not found in PATH",
            "install iproute2",
        ),
        required(
            "nft",
            facts.has_nft,
            "nft is in PATH",
            "nft not found in PATH",
            "install nftables",
        ),
        monitoring(
            "net-raw",
            facts
                .is_net_raw
                .then_some(())
                .ok_or_else(|| "CAP_NET_RAW is required for network monitoring".into()),
            "CAP_NET_RAW is effective",
            "run Firemage as root or grant CAP_NET_RAW",
        ),
        monitoring(
            "nflog",
            facts.nflog.clone().map_err(|error| {
                format!("nflog is unavailable, denied traffic cannot be logged: {error}")
            }),
            "an nflog group binds",
            "run Firemage as root and load the nfnetlink_log kernel module",
        ),
        monitoring(
            "nft-log-group",
            facts.nft_log_group.clone().map_err(|error| {
                format!("nftables cannot install a netdev log group rule: {error}")
            }),
            "a netdev log group rule installs",
            "run Firemage as root and load the nft_log and nft_limit kernel modules",
        ),
    ]
}
