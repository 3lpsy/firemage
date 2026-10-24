mod client;
mod matching;
mod path;
mod policy;
mod rewrite;
mod template;
mod timeout;
mod upstream;
mod validation;

pub use client::is_client_label;

pub use firemage_request_signing::{SigningConfig, ValueSource};
pub use matching::{Decision, is_glob_match};
pub use path::{canonical_path, is_path_prefix_match};
pub use policy::{
    EgressPolicy, HttpProxy, HttpRule, HttpScheme, RuleAction, SchemeMatch, UpstreamProxy,
};
pub use timeout::{DEFAULT_UPSTREAM_TIMEOUT_SECS, UPSTREAM_TIMEOUT_SECS};
pub use upstream::UpstreamRoute;
pub use validation::is_host_pattern;

mod socks;
mod websocket;
pub use socks::{
    SocksDestination, SocksLimits, SocksListener, SocksPortRange, SocksRule, SocksTransport,
    SocksUdpOptions, decide_socks,
};
pub use websocket::{
    DEFAULT_WEBSOCKET_IDLE_TIMEOUT_SECS, WEBSOCKET_IDLE_TIMEOUT_SECS, WebSocketOptions,
};

mod tunnel;
pub use tunnel::{TcpTunnel, TunnelDestination};

pub use firemage_outbound_types::{DelegatedHosts, DestinationDns, OutboundDnsDelegation};

mod composition;
pub use composition::{PolicyRevision, ResolvedHttpRule, RuleOrigin, compose_policies};
