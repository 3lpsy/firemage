use crate::{Capture, CaptureReason, Live, Netmon};
use firemage_network::MonitorRules;
use firemage_wire::{MonitoringLevel, NetworkEvent};
use std::sync::{Arc, Mutex, atomic::AtomicU64};
use tokio_util::sync::CancellationToken;

impl Capture {
    /// The writer task has been joined: a stop drained the capture.
    pub fn is_drained(&self) -> bool {
        self.writer.lock().is_ok_and(|writer| writer.is_none())
    }
}

impl Netmon<'_> {
    /// A capture without kernel sockets, for tests of the writer, markers and the history a
    /// capture leaves behind.
    pub async fn register_detached(
        &self,
        owner: &str,
        vm: &str,
        run: Option<&str>,
        reason: CaptureReason,
        nflog_unavailable: bool,
    ) -> anyhow::Result<(Arc<Capture>, tokio::sync::mpsc::Sender<NetworkEvent>)> {
        let _history = self.lock_network_history().await;
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let rows = firemage_queries::count_events_in_scope(self.host.db(), owner, vm, run).await?;
        let capture = Arc::new(Capture {
            websockets: Mutex::new(Default::default()),
            vm_id: vm.into(),
            owner: owner.into(),
            run: run.map(str::to_owned),
            guest: std::net::Ipv4Addr::new(172, 30, 0, 2).into(),
            level: MonitoringLevel::Metadata,
            rules: MonitorRules {
                group: Some(4096),
                rate: 2000,
            },
            session: None,
            tx: tx.clone(),
            sink_dropped: AtomicU64::new(0),
            live: Arc::new(Mutex::new(Live {
                rows,
                capped: rows >= self.host.config().network_max_rows(),
                nflog_unavailable,
                ..Default::default()
            })),
            admission_closed: CancellationToken::new(),
            counter_read: tokio::sync::Mutex::new(()),
            checkpoint: tokio::sync::Mutex::new(()),
            stop_reason: Mutex::new(Default::default()),
            stop: CancellationToken::new(),
            writer: Mutex::new(None),
        });
        self.register_capture(capture.clone(), rx, reason).await?;
        Ok((capture, tx))
    }
}
