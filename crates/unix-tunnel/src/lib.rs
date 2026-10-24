mod channel;
mod connect;
mod decide;
mod discovery;
mod endpoint;
mod grant;
mod helper;
mod inspect;
mod launch;
mod path;
mod pins;

pub use connect::{connect, connect_endpoint};
pub use decide::{
    DirectoryFacts, Peer, PeerSource, PinnedPeer, ReservedPeers, SocketFacts, decide, diagnose,
    ensure_metadata,
};
pub use discovery::{Observation, accepted_peer, observe, observe_endpoint};
pub use endpoint::HostEndpoint;
pub use grant::{Grant, ResolvedGrant, authorize, validate_grants};
pub use helper::run_inherited;
pub use inspect::{Inspection, inspect};
pub use pins::last_failure;

#[cfg(test)]
#[path = "tests/decide_tests.rs"]
mod decide_tests;
#[cfg(test)]
mod tests;
