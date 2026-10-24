mod command;
mod context;
mod coordination;
mod coordination_open;
mod fingerprints;
mod inspection;
mod inventory;
mod kernel_routes;
mod legacy_firewall;
mod legacy_normalize;
mod lifecycle;
mod orphan;
mod owned_route;
pub(crate) mod ownership;
mod recovery;
mod route_checks;
pub(crate) mod routes;
mod tag;
mod traffic_gate;
pub use orphan::{cleanup_shared, recover_orphan};
pub(crate) mod created;
pub use inventory::owned_network_ids;
mod legacy;
mod legacy_proof;
mod legacy_routes;
mod legacy_syntax;
pub(crate) use command::Mutation;
pub use context::RoutingContext;
pub use coordination::routing_lock_readiness;
pub(crate) use inspection::Snapshot;
pub(crate) use lifecycle::*;
pub use recovery::{RecoveryAdmission, recover};
pub(crate) use tag::{Phase, Tag};

#[cfg(test)]
#[path = "tests/legacy_tests.rs"]
mod legacy_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use recovery::recover_locked;
#[cfg(test)]
pub(crate) use tests::fixture_with_id as recovery_fixture;

#[cfg(test)]
#[path = "tests/kernel_tests.rs"]
mod kernel_tests;
