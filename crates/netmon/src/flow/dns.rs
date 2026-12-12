//! DNS transactions awaiting their response; each becomes one `Dns` row.
use super::key::FlowKey;
use crate::{
    decode::{DnsMessage, qtype_name},
    event::blank,
    limits::{DNS_PENDING, DNS_TIMEOUT_SECS},
};
use firemage_wire_network::{NetworkEvent, NetworkEventKind, Verdict};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

const TIMEOUT_MS: i64 = DNS_TIMEOUT_SECS * 1000;

struct Pending {
    key: FlowKey,
    at: i64,
    qname: String,
    qtype: u16,
    sequence: u64,
    verdict: Verdict,
}

#[derive(Default)]
pub(super) struct DnsPending {
    map: HashMap<(FlowKey, u16), Pending>,
    order: BTreeMap<u64, (FlowKey, u16)>,
    next_sequence: u64,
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
        let id = (key, message.id);
        if let Some(previous) = self.map.remove(&id) {
            self.order.remove(&previous.sequence);
        }
        while self.map.len() >= DNS_PENDING {
            let Some((_, id)) = self.order.pop_first() else {
                break;
            };
            if let Some(pending) = self.map.remove(&id) {
                out.push(row(&pending, None, at, pending.verdict));
            }
        }
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_add(1);
        self.map.insert(
            id,
            Pending {
                key,
                at,
                qname: message.qname.clone(),
                qtype: message.qtype,
                sequence,
                verdict,
            },
        );
        self.order.insert(sequence, id);
    }

    pub fn response(
        &mut self,
        key: &FlowKey,
        message: &DnsMessage,
        at: i64,
        verdict: Verdict,
    ) -> Option<NetworkEvent> {
        let id = (*key, message.id);
        let pending = self.map.get(&id)?;
        if pending.qtype != message.qtype || !pending.qname.eq_ignore_ascii_case(&message.qname) {
            return None;
        }
        let pending = self.map.remove(&id)?;
        self.order.remove(&pending.sequence);
        Some(row(&pending, Some(message), at, verdict))
    }

    /// Emits queries older than the timeout without a response.
    pub fn expire(
        &mut self,
        now: i64,
        out: &mut Vec<NetworkEvent>,
        verdict: impl Fn(&FlowKey) -> Option<Verdict>,
    ) {
        self.drain(|pending| now - pending.at >= TIMEOUT_MS, now, out, &verdict);
    }

    pub fn flush(
        &mut self,
        now: i64,
        out: &mut Vec<NetworkEvent>,
        verdict: impl Fn(&FlowKey) -> Option<Verdict>,
    ) {
        self.drain(|_| true, now, out, &verdict);
    }

    fn drain(
        &mut self,
        due: impl Fn(&Pending) -> bool,
        now: i64,
        out: &mut Vec<NetworkEvent>,
        verdict: &dyn Fn(&FlowKey) -> Option<Verdict>,
    ) {
        while let Some((&sequence, &id)) = self.order.first_key_value() {
            match self.map.entry(id) {
                std::collections::hash_map::Entry::Vacant(_) => {
                    self.order.remove(&sequence);
                }
                std::collections::hash_map::Entry::Occupied(entry) if due(entry.get()) => {
                    let pending = entry.remove();
                    self.order.remove(&sequence);
                    out.push(row(
                        &pending,
                        None,
                        now,
                        verdict(&pending.key).unwrap_or(pending.verdict),
                    ));
                }
                std::collections::hash_map::Entry::Occupied(_) => break,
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

#[cfg(test)]
mod tests;
