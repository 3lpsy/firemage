use firemage_network::{Counter, MonitorRules};
use firemage_wire::{MonitoringLevel, NetworkEvent};
use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
    sync::{Arc, Mutex, atomic::AtomicU64},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Live captures by VM id; the runtime owns the table and lends it to each `Netmon` view.
pub type Captures = Arc<Mutex<HashMap<String, Arc<Capture>>>>;

/// Refusal to clear a scope that is still being captured; the server answers 409.
#[derive(Debug)]
pub struct CaptureActive;
impl std::fmt::Display for CaptureActive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("network history is active; stop the VM or pick a finished run")
    }
}
impl std::error::Error for CaptureActive {}

/// Totals the writer keeps in memory; the summary merges them while the capture is live.
#[derive(Debug, Default, Clone)]
pub struct Live {
    pub rows: u64,
    pub capped: bool,
    pub dropped: u64,
    /// Rule counters accumulated across `replace_rules` resets.
    pub counters: BTreeMap<String, Counter>,
    /// Last raw reading, subtracted to turn readings into deltas.
    pub last: BTreeMap<String, Counter>,
    pub stats: firemage_netmon::Stats,
    pub base_stats: firemage_netmon::Stats,
    pub nflog_unavailable: bool,
}

/// One monitored VM: kernel session, writer task and shared totals.
pub struct Capture {
    pub(super) websockets: Mutex<super::websocket::Sessions>,
    pub vm_id: String,
    pub owner: String,
    pub run: Option<String>,
    pub guest: IpAddr,
    pub level: MonitoringLevel,
    pub rules: MonitorRules,
    pub(super) session: Option<Arc<firemage_netmon::Session>>,
    pub(super) tx: mpsc::Sender<NetworkEvent>,
    /// Events the proxy sink could not queue; the writer folds them into `dropped` markers.
    pub(super) sink_dropped: AtomicU64,
    pub(super) live: Arc<Mutex<Live>>,
    pub(super) admission_closed: CancellationToken,
    pub(super) counter_read: tokio::sync::Mutex<()>,
    pub(super) checkpoint: tokio::sync::Mutex<()>,
    pub(super) stop_reason: Mutex<super::reasons::CaptureStopReason>,
    pub(super) stop: CancellationToken,
    pub(super) writer: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl Capture {
    /// Follows a live policy edit: flows into the new listener set count as proxied.
    pub fn set_listeners(&self, listeners: Vec<(std::net::IpAddr, u16)>) {
        if let Some(session) = &self.session {
            session.set_listeners(listeners);
        }
    }
    pub fn live(&self) -> anyhow::Result<Live> {
        let mut live = self
            .live
            .lock()
            .map_err(|_| anyhow::anyhow!("capture totals unavailable"))?
            .clone();
        if let Some(session) = &self.session {
            live.stats = super::totals::add_stats(live.base_stats, session.stats());
        }
        Ok(live)
    }
    pub fn is_persistent(&self) -> bool {
        self.run.is_none()
    }
    /// Non-blocking hand-off from the proxy sink; a full channel counts as a drop.
    pub fn offer(&self, event: NetworkEvent) {
        if self.admission_closed.is_cancelled() {
            return;
        }
        if self.tx.try_send(event).is_err() {
            self.sink_dropped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    pub fn pcap_bytes(&self) -> u64 {
        self.session.as_ref().map_or(0, |s| s.pcap_bytes())
    }
}
