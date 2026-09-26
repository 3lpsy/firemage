//! Kernel-facing half of per-VM network monitoring: AF_PACKET flows on the TAP,
//! nflog denials, first-packet decoding, an optional pcap ring, and `NetworkEvent` output.
pub mod decode;
mod event;
pub mod flow;
pub mod limits;
pub mod nflog;
pub mod packet;
pub mod pcap;
pub mod sampling;
mod session;
mod sink;
mod sockopt;
#[cfg(test)]
pub(crate) mod testutil;

pub use session::{PcapConfig, Session, SessionConfig, Stats};
pub use sink::{Bounded, Sink};
