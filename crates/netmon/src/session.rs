//! One monitored TAP: an AF_PACKET reader plus an optional nflog reader.
use crate::{
    event::now_ms,
    flow::FlowTable,
    nflog,
    packet::{self, RawSocket},
    pcap::Ring,
    sink::Sink,
};
use anyhow::Context as _;
use firemage_wire::NetworkEvent;
use std::{
    net::IpAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
};

#[derive(Clone, Debug)]
pub struct PcapConfig {
    /// Active file; the previous half lives at `<path>.1`.
    pub path: PathBuf,
    /// Cap for both halves together.
    pub max_bytes: u64,
    pub full_payload: bool,
}

#[derive(Clone, Debug)]
pub struct SessionConfig {
    /// TAP interface name.
    pub interface: String,
    pub guests: Vec<IpAddr>,
    pub nflog_group: Option<u16>,
    pub pcap: Option<PcapConfig>,
    /// Gateway proxy and tunnel endpoints whose flows are `proxied`.
    pub listeners: Vec<(IpAddr, u16)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub packets: u64,
    /// Host -> guest.
    pub bytes_in: u64,
    /// Guest -> host.
    pub bytes_out: u64,
    pub denied_packets: u64,
    pub denied_bytes: u64,
    pub sampled: bool,
}

/// Counters and flags shared by the session handle and its reader threads.
#[derive(Default)]
pub(crate) struct Shared {
    pub stop: AtomicBool,
    pub finished: AtomicBool,
    pub packets: AtomicU64,
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
    pub denied_packets: AtomicU64,
    pub denied_bytes: AtomicU64,
    pub sampled: AtomicBool,
    pub dropped: AtomicU64,
    pub pcap_bytes: AtomicU64,
}

/// Everything a reader thread needs; cloned into each thread.
#[derive(Clone)]
pub(crate) struct Context {
    pub shared: Arc<Shared>,
    pub table: Arc<Mutex<FlowTable>>,
    pub pcap: Arc<Mutex<Option<Ring>>>,
    pub sink: Arc<dyn Sink>,
}

impl Context {
    pub fn emit(&self, event: NetworkEvent) {
        if !self.sink.emit(event) {
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn take_events(&self, table: &mut FlowTable) -> Vec<NetworkEvent> {
        self.shared
            .dropped
            .fetch_add(table.take_dropped(), Ordering::Relaxed);
        table.take_events()
    }

    pub fn emit_all(&self, events: Vec<NetworkEvent>) {
        for event in events {
            self.emit(event);
        }
    }

    pub fn flush_pcap(&self) {
        if let Some(ring) = lock(&self.pcap).as_mut() {
            let _ = ring.flush();
            self.shared
                .pcap_bytes
                .store(ring.bytes(), Ordering::Relaxed);
        }
    }
}

pub struct Session {
    ctx: Context,
    packet_thread: Mutex<Option<JoinHandle<()>>>,
    nflog_thread: Mutex<Option<JoinHandle<()>>>,
}

impl Session {
    /// Binds AF_PACKET before any traffic, binds nflog when a group is given, then starts the readers.
    pub fn start(config: SessionConfig, sink: Arc<dyn Sink>) -> anyhow::Result<Session> {
        let socket = config.nflog_group.map(nflog::Socket::open).transpose()?;
        Self::start_reserved(config, sink, socket)
    }

    /// Keeps the selected nflog group bound from rule installation through reader startup.
    pub fn start_reserved(
        config: SessionConfig,
        sink: Arc<dyn Sink>,
        nflog_socket: Option<nflog::Socket>,
    ) -> anyhow::Result<Session> {
        anyhow::ensure!(
            config.nflog_group == nflog_socket.as_ref().map(nflog::Socket::group),
            "nflog reservation does not match capture configuration"
        );
        let socket = RawSocket::open(&config.interface)
            .with_context(|| format!("open AF_PACKET on {}", config.interface))?;
        let pcap = config
            .pcap
            .as_ref()
            .map(Ring::open)
            .transpose()
            .map_err(|error| {
                let message = format!("open pcap ring: {error}");
                anyhow::Error::new(error).context(message)
            })?;
        let shared = Arc::new(Shared::default());
        if let Some(ring) = &pcap {
            shared.pcap_bytes.store(ring.bytes(), Ordering::Relaxed);
        }
        let table = FlowTable::new_many(config.guests, nflog_socket.is_some())?
            .with_listeners(config.listeners.clone());
        let ctx = Context {
            shared,
            table: Arc::new(Mutex::new(table)),
            pcap: Arc::new(Mutex::new(pcap)),
            sink,
        };
        let packet_ctx = ctx.clone();
        let buffer =
            crate::limits::read_buffer(config.pcap.as_ref().is_some_and(|p| p.full_payload));
        let packet_thread = std::thread::Builder::new()
            .name("netmon-packet".into())
            .spawn(move || packet::reader::run(socket, packet_ctx, buffer))
            .context("spawn packet reader")?;
        let nflog_thread = match nflog_socket {
            Some(socket) => {
                let nflog_ctx = ctx.clone();
                match std::thread::Builder::new()
                    .name("netmon-nflog".into())
                    .spawn(move || nflog::reader::run(socket, nflog_ctx))
                {
                    Ok(thread) => Some(thread),
                    Err(error) => {
                        // A failed second spawn must not detach the already-running packet reader.
                        ctx.shared.stop.store(true, Ordering::Release);
                        let _ = packet_thread.join();
                        return Err(error).context("spawn nflog reader");
                    }
                }
            }
            None => None,
        };
        Ok(Session {
            ctx,
            packet_thread: Mutex::new(Some(packet_thread)),
            nflog_thread: Mutex::new(nflog_thread),
        })
    }

    /// Stops the readers, emits open buckets and closes the pcap ring; safe to call twice.
    pub fn stop(&self) -> Stats {
        self.ctx.shared.stop.store(true, Ordering::Release);
        for thread in [&self.packet_thread, &self.nflog_thread] {
            if let Some(handle) = lock(thread).take() {
                let _ = handle.join();
            }
        }
        let events = {
            let mut table = lock(&self.ctx.table);
            table.flush(now_ms());
            self.ctx.take_events(&mut table)
        };
        self.ctx.emit_all(events);
        self.ctx.flush_pcap();
        lock(&self.ctx.pcap).take();
        self.stats()
    }

    /// The readers exited on their own because the interface disappeared.
    /// Replaces the gateway listener endpoints whose flows count as proxied.
    pub fn set_listeners(&self, listeners: Vec<(std::net::IpAddr, u16)>) {
        self.ctx
            .table
            .lock()
            .expect("flow table")
            .set_listeners(listeners);
    }
    pub fn is_finished(&self) -> bool {
        self.ctx.shared.finished.load(Ordering::Acquire)
    }

    pub fn stats(&self) -> Stats {
        let s = &self.ctx.shared;
        Stats {
            packets: s.packets.load(Ordering::Relaxed),
            bytes_in: s.bytes_in.load(Ordering::Relaxed),
            bytes_out: s.bytes_out.load(Ordering::Relaxed),
            denied_packets: s.denied_packets.load(Ordering::Relaxed),
            denied_bytes: s.denied_bytes.load(Ordering::Relaxed),
            sampled: s.sampled.load(Ordering::Relaxed),
        }
    }

    /// Drops since the last call: sink refusals, DNS decode limits, kernel `tp_drops` and netlink ENOBUFS.
    pub fn take_dropped(&self) -> u64 {
        self.ctx.shared.dropped.swap(0, Ordering::Relaxed)
    }

    pub fn flush_pcap(&self) {
        self.ctx.flush_pcap();
    }

    pub fn pcap_bytes(&self) -> u64 {
        self.ctx.shared.pcap_bytes.load(Ordering::Relaxed)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Locks through poisoning: a panicked reader must not wedge the session.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
#[path = "tests/session_tests.rs"]
mod tests;
