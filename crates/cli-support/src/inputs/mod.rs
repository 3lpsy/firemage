//! Argument forms of the resource documents: every create verb accepts either `--file` or
//! the fields as flags, so a workflow can stay one readable command per resource.
mod exclusive;
mod network;
mod policy;
mod proxy;
mod vm;

use exclusive::ensure_exclusive;

pub use network::NetworkArgs;
pub use policy::{PolicyArgs, PolicyFile};
pub use proxy::ProxyArgs;
pub use vm::VmArgs;

#[cfg(test)]
mod tests;
