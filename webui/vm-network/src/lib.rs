//! Network tab of the VM page: monitored flows, proxy requests, tunnels and DNS per VM or run.
mod actions;
mod filters;
mod markers;
mod monitoring;
mod panel;
mod query;
mod rows;
mod summary;
mod table;
#[cfg(test)]
mod tests;
mod websocket;
pub use panel::Network;
