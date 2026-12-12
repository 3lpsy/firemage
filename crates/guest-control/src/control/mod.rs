mod mounts;
mod progress;
mod service;
mod shutdown;
mod state;
mod terminal;

use firemage_guest_workload::ensure_root;
pub use service::serve;

#[cfg(test)]
mod tests;
