mod connection;
mod route;
pub use connection::{DestinationDns, OutboundConnection};
pub use route::OutboundRoute;

#[cfg(test)]
mod tests;

mod delegation;
mod hosts;
mod subject;
pub use delegation::OutboundDnsDelegation;
pub use hosts::DelegatedHosts;
pub use subject::{GrantOwner, GrantProxy, OwnerRef, ProxyRef, SubjectFields};
