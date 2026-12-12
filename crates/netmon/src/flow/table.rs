//! Per-minute flow buckets bounded by `limits::FLOW_TABLE`.
use super::{
    dns::DnsPending,
    entry::Entry,
    key::{FlowKey, bucket_start},
};
use crate::{
    decode::{Decoded, inspect, parse_dns},
    limits::{DECODE_PACKETS, DNS_DECODE_PPS, FLOW_TABLE},
    packet::Packet,
};
use firemage_wire_network::{NetworkEvent, Verdict};
use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
};

pub struct FlowTable {
    guests: Vec<IpAddr>,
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
    dns_second: i64,
    dns_decoded: u32,
    dropped: u64,
    out: Vec<NetworkEvent>,
}

impl FlowTable {
    /// `nflog` marks whether denials are observed; without it verdicts are `Unknown`.
    pub fn new(guest: IpAddr, nflog: bool) -> Self {
        Self::with_capacity(guest, nflog, FLOW_TABLE)
    }

    pub fn new_many(guests: Vec<IpAddr>, nflog: bool) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !guests.is_empty() && guests.len() <= 2,
            "capture requires guest identities"
        );
        let mut table = Self::new(guests[0], nflog);
        table.guests = guests;
        Ok(table)
    }

    pub fn with_capacity(guest: IpAddr, nflog: bool, capacity: usize) -> Self {
        Self {
            guests: vec![guest],
            nflog,
            listeners: Vec::new(),
            capacity: capacity.max(1),
            entries: HashMap::new(),
            recent: BTreeMap::new(),
            next_seq: 0,
            dns: DnsPending::default(),
            dns_second: i64::MIN,
            dns_decoded: 0,
            dropped: 0,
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
    fn verdict(listeners: &[(IpAddr, u16)], nflog: bool, key: &FlowKey, entry: &Entry) -> Verdict {
        let listener = key.proto == crate::packet::Proto::Tcp
            && key
                .remote_port
                .is_some_and(|port| listeners.contains(&(key.remote, port)));
        if listener && !entry.is_denied_only() {
            Verdict::Proxied
        } else if matches!(
            key.proto,
            crate::packet::Proto::Tcp | crate::packet::Proto::Udp
        ) && key.guest_port.is_none()
            && !entry.is_denied_only()
        {
            Verdict::Unknown
        } else {
            entry.verdict(nflog)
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

    pub fn take_dropped(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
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
        let (key, from_guest) = FlowKey::normalize_many(packet, &self.guests, from_guest);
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
        let (key, from_guest) = FlowKey::normalize_many(packet, &self.guests, from_guest);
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
        let (entries, nflog) = (&self.entries, self.nflog);
        self.dns
            .expire(now, &mut self.out, |key| verdict_for(entries, nflog, key));
        while let Some((&index, &key)) = self.recent.first_key_value() {
            let expired = self.entries.get(&key).is_some_and(|e| e.is_expired(now));
            if !expired {
                break;
            }
            self.recent.remove(&index);
            if let Some(entry) = self.entries.remove(&key) {
                let verdict = Self::verdict(&self.listeners, self.nflog, &key, &entry);
                self.out.push(entry.to_event(&key, verdict));
            }
        }
    }

    /// Emits everything, in bucket order.
    pub fn flush(&mut self, now: i64) {
        let (entries, nflog) = (&self.entries, self.nflog);
        self.dns
            .flush(now, &mut self.out, |key| verdict_for(entries, nflog, key));
        let mut entries: Vec<_> = self.entries.drain().collect();
        self.recent.clear();
        entries.sort_by_key(|(_, e)| (e.bucket, e.first_seen));
        for (key, entry) in entries {
            let verdict = Self::verdict(&self.listeners, self.nflog, &key, &entry);
            self.out.push(entry.to_event(&key, verdict));
        }
    }

    /// Finds or creates the entry for `key`, rolling its bucket over and evicting when full.
    fn touch(&mut self, key: FlowKey, at: i64) -> &mut Entry {
        if self.entries.len() >= self.capacity && !self.entries.contains_key(&key) {
            self.evict();
        }
        let entry = match self.entries.entry(key) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                let seq = self.next_seq;
                self.next_seq += 1;
                self.recent.insert((at, seq), key);
                return slot.insert(Entry::new(at, seq));
            }
            std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
        };
        let rollover = bucket_start(at) > entry.bucket;
        if rollover {
            let verdict = Self::verdict(&self.listeners, self.nflog, &key, entry);
            self.out.push(entry.to_event(&key, verdict));
        }
        let recent = &mut self.recent;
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
            let verdict = Self::verdict(&self.listeners, self.nflog, &key, &entry);
            self.out.push(entry.to_event(&key, verdict));
        }
    }

    /// DNS transactions keep arriving on reused sockets; other protocols need only initial metadata.
    fn inspect(&mut self, key: FlowKey, packet: &Packet, bytes: &[u8], at: i64) {
        let payload = packet.payload(bytes);
        let Some(entry) = self.entries.get_mut(&key) else {
            self.dropped = self.dropped.saturating_add(1);
            return;
        };
        let is_dns = matches!(
            key.proto,
            crate::packet::Proto::Tcp | crate::packet::Proto::Udp
        ) && (key.guest_port == Some(53) || key.remote_port == Some(53));
        if payload.is_empty() {
            return;
        }
        let decoded = if is_dns {
            let second = at.div_euclid(1000);
            if second > self.dns_second {
                self.dns_second = second;
                self.dns_decoded = 0;
            }
            if self.dns_decoded >= DNS_DECODE_PPS {
                self.dropped = self.dropped.saturating_add(1);
                return;
            }
            self.dns_decoded += 1;
            let payload = if key.proto == crate::packet::Proto::Tcp {
                payload.get(2..)
            } else {
                Some(payload)
            };
            payload.and_then(parse_dns).map(Decoded::Dns)
        } else {
            if entry.meta.decoded >= DECODE_PACKETS {
                return;
            }
            entry.meta.decoded += 1;
            inspect(key.proto, key.guest_port, key.remote_port, payload)
        };
        let Some(decoded) = decoded else { return };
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

fn verdict_for(entries: &HashMap<FlowKey, Entry>, nflog: bool, key: &FlowKey) -> Option<Verdict> {
    entries.get(key).map(|entry| entry.verdict(nflog))
}
