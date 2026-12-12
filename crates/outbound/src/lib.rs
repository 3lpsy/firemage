mod addresses;
pub use addresses::*;
mod host_addresses;
pub use host_addresses::is_host_address;
mod pinned;
mod unavailable;
pub use unavailable::{Unavailable, is_unavailable};
mod public;
pub use public::PublicResolver;
pub mod transport;
pub use pinned::*;

#[cfg(test)]
mod tests;

mod request;
pub use request::send_target;

mod streaming;
pub use streaming::send_streaming;

mod dns;
pub use dns::destination_targets;

mod routed;
pub use firemage_outbound_types::DelegatedHosts;
mod failure;
pub use failure::OutboundFailure;
pub use routed::{ConnectionAuthorizer, RoutedClient};

mod proxy_credentials;
pub use proxy_credentials::*;

mod operation_secrets;
pub use operation_secrets::OperationSecrets;

mod client;
pub use client::*;
