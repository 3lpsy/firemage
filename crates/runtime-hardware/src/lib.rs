mod actor;
mod backends;
mod catalog;
mod claims;
mod discovery;
#[cfg(any(test, feature = "broker-fixture"))]
mod fixture;
mod guest_env;
mod host;
mod host_endpoint;
mod lifecycle;
mod monitoring;
mod operations;
mod physical;
mod ports;
mod raw;
mod raw_guest;
mod recovery;
mod relay;
mod resolve;
mod start;
mod state;
mod status;
mod stop;
mod views;

pub use actor::HardwareActor;
pub use host::{HardwareBroker, HardwareHost};
pub(crate) use raw_guest::RawGuestAttachment;
pub use state::Hardware;

#[cfg(test)]
mod tests;

mod resource_owner;
pub use resource_owner::OwnerAuthority;
