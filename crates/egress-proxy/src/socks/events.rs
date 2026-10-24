use super::routing;
use crate::{EgressSink, ProxyEvent, ProxyKind};
use firemage_egress_policy::{EgressPolicy, SocksTransport};
use firemage_socks_protocol::Address;
use firemage_wire::Verdict;

/// Keep outcomes structural: protocol-validated destination, selected origin and fixed reasons.
pub(super) fn outcome(
    vm: &str,
    policy: &EgressPolicy,
    transport: SocksTransport,
    address: &Address,
    index: Option<usize>,
    verdict: Verdict,
    reason: Option<&'static str>,
) -> ProxyEvent {
    let mut event = ProxyEvent::new(vm, ProxyKind::Socks { transport }, verdict);
    let (host, port) = routing::host(address);
    event.host = Some(host);
    event.port = Some(port);
    event.rule = index.map(|index| index.to_string());
    event.reason = reason.map(str::to_owned);
    if let Some(rule) = index.and_then(|index| policy.socks.get(index)) {
        let route = rule
            .upstream
            .as_ref()
            .and_then(|route| route.resolved_proxy().ok());
        event.detail = Some(serde_json::json!({
            "origin":rule.origin,
            "dns":route.map(|proxy|proxy.map_or(firemage_wire::DestinationDns::Server, |proxy|proxy.dns)),
            "route":route.map(|proxy|if proxy.is_some(){"proxy"}else{"direct"}),
        }));
    }
    event
}

/// A noisy association cannot enqueue a failure event for every datagram.
#[derive(Default)]
pub(super) struct Failures(std::sync::atomic::AtomicU8);
impl Failures {
    #[allow(deprecated, reason = "Support Fedora toolchains before Rust 1.95")]
    pub fn emit(&self, sink: &dyn EgressSink, event: ProxyEvent) {
        if self
            .0
            .try_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |count| (count < 16).then_some(count + 1),
            )
            .is_ok()
        {
            sink.emit(event);
        }
    }
}
