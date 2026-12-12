//! Drives a real Firemage host on a disposable Linux machine: the forge-ci guest lane, host
//! preparation, server sessions, guests and cleanup. The acceptance harness and the benchmarks
//! both build on it, so neither re-implements how a host is prepared or torn down.

pub mod cleanup;
pub mod guest;
pub mod host;
pub mod lane;
pub mod process;
pub mod session;
pub mod tls;
pub mod wait;

#[cfg(test)]
mod tests;
