mod key;
mod vault;
pub use vault::*;
#[cfg(test)]
mod tests;

mod managed;
pub use managed::SealedIdentityMaterial;

mod remote_cache;
mod remote_resolution;
mod remote_transport;
mod resolution;
mod resolution_context;
pub use remote_transport::{VaultHttpTransport, VaultRequest, VaultTransport};

mod state;
pub(crate) use state::*;
