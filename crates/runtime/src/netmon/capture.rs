use firemage_network::{Counter, MonitorRules};
use firemage_wire::{MonitoringLevel, NetworkEvent};
use std::{
    collections::{BTreeMap, HashMap},
    net::Ipv4Addr,
    sync::{Arc, Mutex, atomic::AtomicU64},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(crate) type Captures = Arc<Mutex<HashMap<String, Arc<Capture>>>>;

/// Refusal to clear a scope that is still being captured; the server answers 409.
#[derive(Debug)]
pub struct CaptureActive;
impl std::fmt::Display for CaptureActive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("network capture is active; stop the VM or pick a finished run")
    }
}
impl std::error::Error for CaptureActive {}

/// Totals the writer keeps in memory; the summary merges them while the capture is live.
#[derive(Debug, Default, Clone)]
pub(crate) struct Live {
    pub rows: u64,
    pub capped: bool,
    pub dropped: u64,
    /// Rule counters accumulated across `replace_rules` resets.
    pub counters: BTreeMap<String, Counter>,
    /// Last raw reading, subtracted to turn readings into deltas.
    pub last: BTreeMap<String, Counter>,
    pub stats: firemage_netmon::Stats,
    pub nflog_unavailable: bool,
}

/// One monitored VM: kernel session, writer task and shared totals.
pub(crate) struct Capture {
    pub vm_id: String,
    pub owner: String,
    pub run: Option<String>,
    pub guest: Ipv4Addr,
    pub level: MonitoringLevel,
    pub rules: MonitorRules,
    pub(super) session: Option<Arc<firemage_netmon::Session>>,
    pub(super) tx: mpsc::Sender<NetworkEvent>,
    /// Events the proxy sink could not queue; the writer folds them into `dropped` markers.
    pub(super) sink_dropped: AtomicU64,
    pub(super) live: Arc<Mutex<Live>>,
    pub(super) stop: CancellationToken,
    pub(super) writer: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl Capture {
    /// Follows a live policy edit: flows into the new listener set count as proxied.
    pub(crate) fn set_listeners(&self, listeners: Vec<(std::net::IpAddr, u16)>) {
        if let Some(session) = &self.session {
            session.set_listeners(listeners);
        }
    }
    pub fn live(&self) -> Live {
        let mut live = self.live.lock().expect("capture totals").clone();
        if let Some(session) = &self.session {
            live.stats = session.stats();
        }
        live
    }
    pub fn is_persistent(&self) -> bool {
        self.run.is_none()
    }
    /// Non-blocking hand-off from the proxy sink; a full channel counts as a drop.
    pub fn offer(&self, event: NetworkEvent) {
        if self.tx.try_send(event).is_err() {
            self.sink_dropped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    pub fn pcap_bytes(&self) -> u64 {
        self.session.as_ref().map_or(0, |s| s.pcap_bytes())
    }
}
