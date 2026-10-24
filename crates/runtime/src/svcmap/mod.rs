mod broker;
mod connection;
mod lifecycle;
mod live;
mod monitoring;
mod resolve;
mod state;
mod udp;
pub(crate) use state::Services;
mod pending;
mod preflight;
mod transitions;

mod sockets;
pub(crate) use sockets::mark_udp_service;

mod udp_budget;

mod targets;

mod udp_send;

#[cfg(test)]
mod tests;
