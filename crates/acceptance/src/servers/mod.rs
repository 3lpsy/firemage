//! Host-side fixtures the guests talk to: HTTP and HTTPS origins, an authenticating CONNECT
//! upstream and a TCP echo, each on its own threads and stopped when dropped.

mod connect;
mod http;
mod listener;
mod oci;
mod tls;
mod udp;

pub use connect::ConnectProxy;
pub use http::{Origin, Reply, Request};
pub use listener::{Listener, freebind};
pub use oci::OciRegistry;
pub use tls::server_config;
pub use udp::UdpEcho;
