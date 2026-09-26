//! DNS transactions awaiting their response; each becomes one `Dns` row.
use super::key::FlowKey;
use crate::{
    decode::{DnsMessage, qtype_name},
    event::blank,
    limits::{DNS_PENDING, DNS_TIMEOUT_SECS},
};
use firemage_wire::{NetworkEvent, NetworkEventKind, Verdict};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};

const TIMEOUT_MS: i64 = DNS_TIMEOUT_SECS * 1000;

struct Pending {
    key: FlowKey,
    at: i64,
    qname: String,
    qtype: u16,
}

#[derive(Default)]
pub(super) struct DnsPending {
    map: HashMap<(u16, u16), Pending>,
    order: VecDeque<(u16, u16)>,
}

impl DnsPending {
    /// Records a query; the oldest one is emitted when the table is full.
    pub fn query(
        &mut self,
        key: FlowKey,
        message: &DnsMessage,
        at: i64,
        out: &mut Vec<NetworkEvent>,
        verdict: Verdict,
    ) {
        while self.map.len() >= DNS_PENDING {
            let Some(id) = self.order.pop_front() else {
                break;
            };
            if let Some(pending) = self.map.remove(&id) {
                out.push(row(&pending, None, at, verdict));
            }
        }
        let id = (key.guest_port.unwrap_or(0), message.id);
        self.map.insert(
            id,
            Pending {
                key,
                at,
                qname: message.qname.clone(),
                qtype: message.qtype,
            },
        );
        self.order.push_back(id);
    }

    pub fn response(
        &mut self,
        key: &FlowKey,
        message: &DnsMessage,
        at: i64,
        verdict: Verdict,
    ) -> Option<NetworkEvent> {
        let pending = self
            .map
            .remove(&(key.guest_port.unwrap_or(0), message.id))?;
        Some(row(&pending, Some(message), at, verdict))
    }

    /// Emits queries older than the timeout without a response.
    pub fn expire(
        &mut self,
        now: i64,
        out: &mut Vec<NetworkEvent>,
        verdict: impl Fn(&FlowKey) -> Verdict,
    ) {
        self.drain(|pending| now - pending.at >= TIMEOUT_MS, now, out, &verdict);
    }

    pub fn flush(
        &mut self,
        now: i64,
        out: &mut Vec<NetworkEvent>,
        verdict: impl Fn(&FlowKey) -> Verdict,
    ) {
        self.drain(|_| true, now, out, &verdict);
    }

    fn drain(
        &mut self,
        due: impl Fn(&Pending) -> bool,
        now: i64,
        out: &mut Vec<NetworkEvent>,
        verdict: &dyn Fn(&FlowKey) -> Verdict,
    ) {
        while let Some(id) = self.order.front().copied() {
            match self.map.get(&id) {
                None => {
                    self.order.pop_front();
                }
                Some(pending) if due(pending) => {
                    let pending = self.map.remove(&id).expect("checked above");
                    self.order.pop_front();
                    out.push(row(&pending, None, now, verdict(&pending.key)));
                }
                Some(_) => break,
            }
        }
    }
}

fn row(
    pending: &Pending,
    response: Option<&DnsMessage>,
    now: i64,
    verdict: Verdict,
) -> NetworkEvent {
    let key = &pending.key;
    let mut event = blank(NetworkEventKind::Dns, pending.at, verdict);
    event.proto = Some(key.proto.as_str().to_string());
    event.src = Some(key.guest);
    event.src_port = key.guest_port;
    event.dst = Some(key.remote);
    event.dst_port = key.remote_port;
    event.host = Some(pending.qname.clone());
    let mut detail = Map::new();
    detail.insert("qtype".into(), json!(qtype_name(pending.qtype)));
    if let Some(response) = response {
        detail.insert("rcode".into(), json!(response.rcode));
        detail.insert("answers".into(), json!(response.answers));
        event.duration_ms = Some((now - pending.at).max(0) as u64);
    }
    event.detail = Some(Value::Object(detail));
    event
}
