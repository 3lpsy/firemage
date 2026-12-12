//! One live bucket of a flow key and its conversion to a row.
use super::key::{BUCKET_MS, FlowKey, GRACE_MS, bucket_start};
use crate::event::blank;
use firemage_wire_network::{NetworkEvent, NetworkEventKind, Verdict};
use serde_json::{Map, Value, json};

/// Decoded facts that survive bucket rollover for the same key.
#[derive(Clone, Debug, Default)]
pub(super) struct Meta {
    pub host: Option<String>,
    pub method: Option<String>,
    pub path: Option<String>,
    pub alpn: Vec<String>,
    pub proto_guess: Option<&'static str>,
    /// Payload-bearing packets inspected so far.
    pub decoded: u8,
}

#[derive(Debug)]
pub(super) struct Entry {
    pub bucket: i64,
    pub first_seen: i64,
    pub last_seen: i64,
    pub packets: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub denied_packets: u64,
    pub denied_bytes_in: u64,
    pub denied_bytes_out: u64,
    /// Largest sampling ratio applied in this bucket (1 = unsampled).
    pub sampled: u32,
    pub meta: Meta,
    /// Tie-breaker in the recency index.
    pub seq: u64,
}

impl Entry {
    pub fn new(at: i64, seq: u64) -> Self {
        Self {
            bucket: bucket_start(at),
            first_seen: at,
            last_seen: at,
            packets: 0,
            bytes_in: 0,
            bytes_out: 0,
            denied_packets: 0,
            denied_bytes_in: 0,
            denied_bytes_out: 0,
            sampled: 1,
            meta: Meta::default(),
            seq,
        }
    }

    /// Starts the next bucket for the same key, keeping decoded facts.
    pub fn reset(&mut self, at: i64) {
        let meta = std::mem::take(&mut self.meta);
        *self = Self::new(at, self.seq);
        self.meta = meta;
    }

    pub fn is_expired(&self, now: i64) -> bool {
        now >= self.bucket + BUCKET_MS + GRACE_MS
    }

    /// Packets seen on the wire that nflog did not report as dropped.
    pub fn allowed_packets(&self) -> u64 {
        self.packets.saturating_sub(self.denied_packets)
    }

    pub fn is_denied_only(&self) -> bool {
        self.denied_packets > 0 && self.allowed_packets() == 0
    }

    pub fn verdict(&self, nflog: bool) -> Verdict {
        if self.is_denied_only() {
            Verdict::Denied
        } else if nflog {
            Verdict::Allowed
        } else {
            Verdict::Unknown
        }
    }

    pub fn to_event(&self, key: &FlowKey, verdict: Verdict) -> NetworkEvent {
        let kind = if self.is_denied_only() {
            NetworkEventKind::Drop
        } else {
            NetworkEventKind::Flow
        };
        let mut event = blank(kind, self.bucket, verdict);
        event.proto = Some(key.proto.as_str().to_string());
        event.src = Some(key.guest);
        event.src_port = key.guest_port;
        event.dst = Some(key.remote);
        event.dst_port = key.remote_port;
        event.host = self.meta.host.clone();
        event.method = self.meta.method.clone();
        event.path = self.meta.path.clone();
        event.duration_ms = Some((self.last_seen - self.first_seen).max(0) as u64);
        let mut detail = Map::new();
        if self.is_denied_only() {
            event.bytes_in = self.denied_bytes_in;
            event.bytes_out = self.denied_bytes_out;
            detail.insert("packets".into(), json!(self.denied_packets));
        } else {
            event.bytes_in = self.bytes_in;
            event.bytes_out = self.bytes_out;
            detail.insert("packets".into(), json!(self.packets));
            if self.denied_packets > 0 {
                detail.insert("denied_packets".into(), json!(self.denied_packets));
            }
        }
        if let Some(guess) = self.meta.proto_guess {
            detail.insert("proto_guess".into(), json!(guess));
        }
        if !self.meta.alpn.is_empty() {
            detail.insert("alpn".into(), json!(self.meta.alpn));
        }
        if self.sampled > 1 {
            detail.insert("sampled".into(), json!(self.sampled));
        }
        event.detail = Some(Value::Object(detail));
        event
    }
}
