use super::{
    capture::{Capture, Live},
    writer::marker,
};
use crate::Runtime;
use firemage_netmon::{PcapConfig, SessionConfig, limits, nflog};
use firemage_network::MonitorRules;
use firemage_wire::{MonitoringSpec, NetworkAttachment, NetworkSpec};
use serde_json::json;
use std::sync::{Arc, Mutex, atomic::AtomicU64};
use tokio_util::sync::CancellationToken;

/// What `network_tap` decided before installing rules: the nflog group (or none) and rate.
pub(crate) struct MonitorPlan {
    pub rules: MonitorRules,
    pub nflog_unavailable: bool,
}

impl Runtime {
    /// Picks a free nflog group by binding it once (EEXIST means another process holds it);
    /// an unavailable nflog degrades to counters only.
    pub(crate) fn plan_monitor(&self) -> MonitorPlan {
        let taken: Vec<u16> = self
            .captures
            .lock()
            .expect("captures")
            .values()
            .filter_map(|capture| capture.rules.group)
            .collect();
        let mut group = limits::NFLOG_GROUP_BASE;
        loop {
            if taken.contains(&group) {
                group = group.wrapping_add(1);
                continue;
            }
            match nflog::Socket::open(group) {
                Ok(socket) => {
                    drop(socket);
                    return MonitorPlan {
                        rules: MonitorRules {
                            group: Some(group),
                            rate: limits::NFLOG_RATE,
                        },
                        nflog_unavailable: false,
                    };
                }
                Err(nflog::OpenError::GroupBusy) if group < u16::MAX => group += 1,
                Err(error) => {
                    tracing::warn!("nflog unavailable, denied traffic is counted only: {error:?}");
                    return MonitorPlan {
                        rules: MonitorRules {
                            group: None,
                            rate: limits::NFLOG_RATE,
                        },
                        nflog_unavailable: true,
                    };
                }
            }
        }
    }

    /// Opens the kernel sockets on the installed TAP, spawns the writer and registers the
    /// capture. Persistent VMs get a `boot` marker; a failure here fails the start.
    pub(crate) async fn start_capture(
        &self,
        row: &firemage_orm::vms::Model,
        net: &NetworkAttachment,
        monitoring: &MonitoringSpec,
        plan: MonitorPlan,
        run: Option<String>,
        listeners: Vec<(std::net::IpAddr, u16)>,
    ) -> anyhow::Result<()> {
        let (tap, _) = firemage_network::identifiers(&row.id)?;
        let pcap = monitoring.is_pcap().then(|| PcapConfig {
            path: self.pcap_path(&row.id, run.as_deref()),
            max_bytes: self.config.network_pcap_max_bytes(),
            full_payload: self.config.network_pcap_full(),
        });
        let (tx, rx) = tokio::sync::mpsc::channel(limits::CHANNEL);
        let config = SessionConfig {
            interface: tap,
            guest: net.address,
            nflog_group: plan.rules.group,
            pcap,
            listeners,
        };
        let sink = Arc::new(firemage_netmon::Bounded::new(tx.clone()));
        let session =
            tokio::task::spawn_blocking(move || firemage_netmon::Session::start(config, sink))
                .await??;
        let rows = firemage_queries::count_events_in_scope(
            &self.db,
            &row.owner_id,
            &row.id,
            run.as_deref(),
        )
        .await?;
        let live = Live {
            rows,
            capped: rows >= self.config.network_max_rows(),
            nflog_unavailable: plan.nflog_unavailable,
            ..Default::default()
        };
        let capture = Arc::new(Capture {
            vm_id: row.id.clone(),
            owner: row.owner_id.clone(),
            run,
            guest: net.address,
            level: monitoring.level,
            rules: plan.rules,
            session: Some(Arc::new(session)),
            tx,
            sink_dropped: AtomicU64::new(0),
            live: Arc::new(Mutex::new(live)),
            stop: CancellationToken::new(),
            writer: Mutex::new(None),
        });
        self.register_capture(capture, rx).await
    }

    /// Shared tail of `start_capture` and the test path: markers, writer task, registration.
    pub(crate) async fn register_capture(
        &self,
        capture: Arc<Capture>,
        rx: tokio::sync::mpsc::Receiver<firemage_wire::NetworkEvent>,
    ) -> anyhow::Result<()> {
        let mut first = Vec::new();
        if capture.is_persistent() {
            first.push(marker(json!({"kind":"boot"})));
        }
        if capture.live().nflog_unavailable {
            first.push(marker(json!({"kind":"nflog-unavailable"})));
        }
        self.write_batch(&capture, first).await;
        let writer = self.spawn_writer(capture.clone(), rx);
        *capture.writer.lock().expect("writer handle") = Some(writer);
        self.captures
            .lock()
            .expect("captures")
            .insert(capture.vm_id.clone(), capture);
        Ok(())
    }

    /// Stops the capture of a VM: flush open flows, drain the writer, write the `stop` marker
    /// (Persistent) and read the final counters. Idempotent; no capture is a no-op.
    pub(crate) async fn stop_capture(&self, id: &str) {
        let capture = self.captures.lock().expect("captures").remove(id);
        let Some(capture) = capture else {
            return;
        };
        if let Some(session) = &capture.session {
            let session = session.clone();
            let _ = tokio::task::spawn_blocking(move || session.stop()).await;
        }
        capture.stop.cancel();
        let writer = capture.writer.lock().expect("writer handle").take();
        if let Some(writer) = writer {
            let _ = writer.await;
        }
    }

    /// Capture stop followed by TAP and table removal; every stop path funnels through here.
    pub(crate) async fn teardown_network(&self, id: &str) -> anyhow::Result<()> {
        self.stop_capture(id).await;
        firemage_network::remove(id).await
    }

    pub(crate) fn capture(&self, id: &str) -> Option<Arc<Capture>> {
        self.captures.lock().expect("captures").get(id).cloned()
    }
    /// Monitor rules a rule replacement must keep, after banking the counters it will reset.
    pub(crate) async fn monitor_rules_for_replace(&self, id: &str) -> Option<MonitorRules> {
        let capture = self.capture(id)?;
        self.read_counters(&capture).await;
        capture.live.lock().expect("capture totals").last.clear();
        Some(capture.rules)
    }
    /// The Job run a capture belongs to: the active run inserted by `start_job`.
    pub(crate) async fn capture_run(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &firemage_wire::VmSpec,
    ) -> anyhow::Result<Option<String>> {
        if !spec.kind().is_job() {
            return Ok(None);
        }
        Ok(
            firemage_queries::active_run(&self.db, &row.owner_id, &row.id)
                .await?
                .map(|run| run.id),
        )
    }
    pub(crate) async fn network_spec(
        &self,
        owner: &str,
        net: &NetworkAttachment,
    ) -> anyhow::Result<NetworkSpec> {
        let row = firemage_queries::network(&self.db, owner, &net.network).await?;
        Ok(serde_json::from_str(&row.spec)?)
    }
}
