//! Builders for the `NetworkEvent` shapes this crate emits.
use firemage_wire_network::{NetworkEvent, NetworkEventKind, Verdict};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// An event with every optional field unset; `id` is assigned by the database, `run` by the caller.
pub(crate) fn blank(kind: NetworkEventKind, at: i64, verdict: Verdict) -> NetworkEvent {
    NetworkEvent {
        id: 0,
        at,
        run: None,
        kind,
        proto: None,
        src: None,
        src_port: None,
        dst: None,
        dst_port: None,
        host: None,
        method: None,
        path: None,
        status: None,
        rule: None,
        verdict,
        reason: None,
        bytes_in: 0,
        bytes_out: 0,
        duration_ms: None,
        headers: None,
        detail: None,
    }
}

pub(crate) fn marker(at: i64, detail: Value) -> NetworkEvent {
    let mut event = blank(NetworkEventKind::Marker, at, Verdict::Unknown);
    event.detail = Some(detail);
    event
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn now_us() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0)
}
