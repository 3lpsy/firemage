//! Per-minute flow buckets bounded by `limits::FLOW_TABLE`.
use super::{
    dns::DnsPending,
    entry::Entry,
    key::{FlowKey, bucket_start},
};
use crate::{
    decode::{Decoded, inspect},
    limits::{DECODE_PACKETS, FLOW_TABLE},
    packet::Packet,
};
use firemage_wire::{NetworkEvent, Verdict};
use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
};

pub struct FlowTable {
    guest: IpAddr,
    nflog: bool,
    /// Gateway proxy and tunnel endpoints; TCP flows to them are `proxied`, not `allowed`.
    listeners: Vec<(IpAddr, u16)>,
    capacity: usize,
    entries: HashMap<FlowKey, Entry>,
    /// Recency index: (last_seen, seq) -> key. Closed buckets are always older than open
    /// ones here, so evicting from the front takes closed buckets first, then the LRU.
    recent: BTreeMap<(i64, u64), FlowKey>,
    next_seq: u64,
    dns: DnsPending,
    out: Vec<NetworkEvent>,
}

impl FlowTable {
    /// `nflog` marks whether denials are observed; without it verdicts are `Unknown`.
    pub fn new(guest: IpAddr, nflog: bool) -> Self {
        Self::with_capacity(guest, nflog, FLOW_TABLE)
    }

    pub fn with_capacity(guest: IpAddr, nflog: bool, capacity: usize) -> Self {
        Self {
            guest,
            nflog,
            listeners: Vec::new(),
            capacity: capacity.max(1),
            entries: HashMap::new(),
            recent: BTreeMap::new(),
            next_seq: 0,
            dns: DnsPending::default(),
            out: Vec::new(),
        }
    }

    pub fn with_listeners(mut self, listeners: Vec<(IpAddr, u16)>) -> Self {
        self.listeners = listeners;
        self
    }
    /// Live policy edits move listener ports; later buckets follow the new list.
    pub fn set_listeners(&mut self, listeners: Vec<(IpAddr, u16)>) {
        self.listeners = listeners;
    }

    /// The row verdict: nflog decides denials, a gateway listener marks a proxied flow.
    fn verdict(&self, key: &FlowKey, entry: &Entry) -> Verdict {
        let listener = key.proto == crate::packet::Proto::Tcp
            && key
                .remote_port
                .is_some_and(|port| self.listeners.contains(&(key.remote, port)));
        if listener && !entry.is_denied_only() {
            Verdict::Proxied
        } else {
            entry.verdict(self.nflog)
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Events produced since the last call; the caller hands them to the sink.
    pub fn take_events(&mut self) -> Vec<NetworkEvent> {
        std::mem::take(&mut self.out)
    }

    /// A packet seen on the wire, scaled by the sampling `ratio`.
    pub fn observe(
        &mut self,
        packet: &Packet,
        bytes: &[u8],
        from_guest: bool,
        at: i64,
        ratio: u32,
    ) {
        let (key, from_guest) = FlowKey::normalize(packet, self.guest, from_guest);
        let n = u64::from(ratio.max(1));
        let entry = self.touch(key, at);
        entry.packets += n;
        let scaled = u64::from(packet.wire_len) * n;
        if from_guest {
            entry.bytes_out += scaled;
        } else {
            entry.bytes_in += scaled;
        }
        entry.sampled = entry.sampled.max(ratio);
        self.inspect(key, packet, bytes, at);
    }

    /// A packet nftables dropped, as reported by nflog.
    pub fn observe_denied(&mut self, packet: &Packet, bytes: &[u8], from_guest: bool, at: i64) {
        let (key, from_guest) = FlowKey::normalize(packet, self.guest, from_guest);
        let entry = self.touch(key, at);
        entry.denied_packets += 1;
        if from_guest {
            entry.denied_bytes_out += u64::from(packet.wire_len);
        } else {
            entry.denied_bytes_in += u64::from(packet.wire_len);
        }
        self.inspect(key, packet, bytes, at);
    }

    /// Emits buckets past their grace period and timed-out DNS queries.
    pub fn expire(&mut self, now: i64) {
        while let Some((&index, &key)) = self.recent.first_key_value() {
            let expired = self.entries.get(&key).is_some_and(|e| e.is_expired(now));
            if !expired {
                break;
            }
            self.recent.remove(&index);
            if let Some(entry) = self.entries.remove(&key) {
                let verdict = self.verdict(&key, &entry);
                self.out.push(entry.to_event(&key, verdict));
            }
        }
        let (entries, nflog) = (&self.entries, self.nflog);
        self.dns
            .expire(now, &mut self.out, |key| verdict_for(entries, nflog, key));
    }

    /// Emits everything, in bucket order.
    pub fn flush(&mut self, now: i64) {
        let mut entries: Vec<_> = self.entries.drain().collect();
        self.recent.clear();
        entries.sort_by_key(|(_, e)| (e.bucket, e.first_seen));
        let (empty, nflog) = (HashMap::new(), self.nflog);
        self.dns
            .flush(now, &mut self.out, |key| verdict_for(&empty, nflog, key));
        for (key, entry) in entries {
            let verdict = self.verdict(&key, &entry);
            self.out.push(entry.to_event(&key, verdict));
        }
    }

    /// Finds or creates the entry for `key`, rolling its bucket over and evicting when full.
    fn touch(&mut self, key: FlowKey, at: i64) -> &mut Entry {
        if !self.entries.contains_key(&key) {
            if self.entries.len() >= self.capacity {
                self.evict();
            }
            let seq = self.next_seq;
            self.next_seq += 1;
            self.entries.insert(key, Entry::new(at, seq));
            self.recent.insert((at, seq), key);
            return self.entries.get_mut(&key).expect("just inserted");
        }
        let rollover = bucket_start(at) > self.entries[&key].bucket;
        if rollover {
            let entry = &self.entries[&key];
            let verdict = self.verdict(&key, entry);
            self.out.push(entry.to_event(&key, verdict));
        }
        let Self {
            entries, recent, ..
        } = self;
        let entry = entries.get_mut(&key).expect("checked above");
        recent.remove(&(entry.last_seen, entry.seq));
        if rollover {
            entry.reset(at);
        }
        entry.last_seen = entry.last_seen.max(at);
        recent.insert((entry.last_seen, entry.seq), key);
        entry
    }

    fn evict(&mut self) {
        let Some((_, key)) = self.recent.pop_first() else {
            return;
        };
        if let Some(entry) = self.entries.remove(&key) {
            let verdict = self.verdict(&key, &entry);
            self.out.push(entry.to_event(&key, verdict));
        }
    }

    /// Runs the decoders on the first payload-bearing packets of a flow.
    fn inspect(&mut self, key: FlowKey, packet: &Packet, bytes: &[u8], at: i64) {
        let payload = packet.payload(bytes);
        let entry = self.entries.get_mut(&key).expect("touched");
        if payload.is_empty() || entry.meta.decoded >= DECODE_PACKETS {
            return;
        }
        entry.meta.decoded += 1;
        let Some(decoded) = inspect(key.proto, key.guest_port, key.remote_port, payload) else {
            return;
        };
        let meta = &mut entry.meta;
        match decoded {
            Decoded::Tls(hello) => {
                if meta.host.is_none() {
                    meta.host = hello.sni;
                }
                if meta.alpn.is_empty() {
                    meta.alpn = hello.alpn;
                }
            }
            Decoded::Http(request) => {
                if meta.host.is_none() {
                    meta.host = request.host;
                }
                meta.method = Some(request.method);
                meta.path = Some(request.path);
            }
            Decoded::Quic => meta.proto_guess = Some("quic"),
            Decoded::Dns(message) => {
                if meta.host.is_none() {
                    meta.host = Some(message.qname.clone());
                }
                let verdict = entry.verdict(self.nflog);
                if message.is_response {
                    self.out
                        .extend(self.dns.response(&key, &message, at, verdict));
                } else {
                    self.dns.query(key, &message, at, &mut self.out, verdict);
                }
            }
        }
    }
}

fn verdict_for(entries: &HashMap<FlowKey, Entry>, nflog: bool, key: &FlowKey) -> Verdict {
    match entries.get(key) {
        Some(entry) => entry.verdict(nflog),
        None if nflog => Verdict::Allowed,
        None => Verdict::Unknown,
    }
}
