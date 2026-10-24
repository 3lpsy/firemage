mod actor;
mod backends;
mod catalog;
mod claims;
mod discovery;
mod guest_env;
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
pub(crate) use raw_guest::RawGuestAttachment;
pub(crate) use state::Hardware;

#[cfg(test)]
mod tests;
