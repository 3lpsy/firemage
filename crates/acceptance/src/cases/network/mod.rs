//! Case `network`: host-only isolation, dual-stack IPv4+IPv6 concurrent multi-VM isolation,
//! and Firemage-only HTTP/HTTPS/tunnel/SOCKS5 TCP+UDP egress enforcement.

mod isolation;
mod run;

pub use run::run;
