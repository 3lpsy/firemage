mod credential_runtime;
mod host;
mod managed_identities;
pub use credential_runtime::CredentialState;
pub use host::{CredentialHost, CredentialPlatform, CredentialRuntime};
#[cfg(test)]
mod fixture;

mod trust_route;
pub use trust_route::ensure_explicit_trust_route;

#[cfg(feature = "ssh-fixture")]
mod ssh_fixture;
