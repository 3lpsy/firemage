use crate::{
    limits::{BUCKET_GRACE_SECS, BUCKET_SECS},
    packet::{Packet, Proto},
};
use std::net::IpAddr;

pub const BUCKET_MS: i64 = BUCKET_SECS * 1000;
pub const GRACE_MS: i64 = BUCKET_GRACE_SECS * 1000;

/// Five-tuple oriented so the guest side always comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub proto: Proto,
    pub guest: IpAddr,
    pub guest_port: Option<u16>,
    pub remote: IpAddr,
    pub remote_port: Option<u16>,
}

impl FlowKey {
    /// Orients by the guest address; `from_guest_hint` (capture direction) decides when neither side is the guest.
    pub fn normalize(packet: &Packet, guest: IpAddr, from_guest_hint: bool) -> (FlowKey, bool) {
        Self::normalize_many(packet, &[guest], from_guest_hint)
    }
    pub fn normalize_many(
        packet: &Packet,
        guests: &[IpAddr],
        from_guest_hint: bool,
    ) -> (FlowKey, bool) {
        let from_guest = if guests.contains(&packet.src) {
            true
        } else if guests.contains(&packet.dst) {
            false
        } else {
            from_guest_hint
        };
        let key = if from_guest {
            FlowKey {
                proto: packet.proto,
                guest: packet.src,
                guest_port: packet.src_port,
                remote: packet.dst,
                remote_port: packet.dst_port,
            }
        } else {
            FlowKey {
                proto: packet.proto,
                guest: packet.dst,
                guest_port: packet.dst_port,
                remote: packet.src,
                remote_port: packet.src_port,
            }
        };
        (key, from_guest)
    }
}

/// Start of the minute bucket containing `at_ms`.
pub fn bucket_start(at_ms: i64) -> i64 {
    at_ms.div_euclid(BUCKET_MS) * BUCKET_MS
}
