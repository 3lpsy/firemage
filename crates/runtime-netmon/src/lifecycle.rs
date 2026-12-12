use super::{
    capture::{Capture, Live},
    reasons::{CaptureReason, CaptureStopReason},
    writer::marker,
};
use crate::Netmon;
use firemage_netmon::{PcapConfig, SessionConfig, limits, nflog};
use firemage_network::MonitorRules;
use firemage_wire::{MonitoringSpec, NetworkAttachment, NetworkSpec};
use serde_json::json;
use std::sync::{Arc, Mutex, atomic::AtomicU64};
use tokio_util::sync::CancellationToken;

/// Capture intent and nflog settings selected before installing monitoring rules.
pub struct MonitorPlan {
    pub rules: MonitorRules,
    pub nflog_unavailable: bool,
    pub reason: CaptureReason,
    nflog: Option<nflog::Socket>,
}

impl Netmon<'_> {
    /// Acquire after runtime VM/network locks; excludes clears from capture transitions.
    pub(super) async fn lock_network_history(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.host.lock("network-history").await
    }

    /// Reserves a free nflog group until the capture reader takes ownership;
    /// an unavailable nflog degrades to counters only.
    pub fn plan_monitor(&self, reason: CaptureReason) -> MonitorPlan {
        let taken: Vec<u16> = match self.capture_registry() {
            Ok(registry) => registry
                .values()
                .filter_map(|capture| capture.rules.group)
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "capture registry unavailable");
                return MonitorPlan {
                    rules: MonitorRules {
                        group: None,
                        rate: limits::NFLOG_RATE,
                    },
                    nflog_unavailable: true,
                    nflog: None,
                    reason,
                };
            }
        };
        let mut group = limits::NFLOG_GROUP_BASE;
        loop {
            if taken.contains(&group) {
                group = group.wrapping_add(1);
                continue;
            }
            match nflog::Socket::open(group) {
                Ok(socket) => {
                    return MonitorPlan {
                        rules: MonitorRules {
                            group: Some(group),
                            rate: limits::NFLOG_RATE,
                        },
                        nflog_unavailable: false,
                        nflog: Some(socket),
                        reason,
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
                        nflog: None,
                        reason,
                    };
                }
            }
        }
    }

    /// Opens the kernel sockets on the installed TAP, spawns the writer and registers the
    /// capture. New Persistent boots get a `boot` marker; recovery preserves their history.
    #[tracing::instrument(name = "vm", skip_all, fields(vm = %row.id, log_source = "network"))]
    pub async fn start_capture(
        &self,
        row: &firemage_orm::vms::Model,
        net: &NetworkAttachment,
        monitoring: &MonitoringSpec,
        plan: MonitorPlan,
        run: Option<String>,
        listeners: Vec<(std::net::IpAddr, u16)>,
    ) -> anyhow::Result<()> {
        let _history = self.lock_network_history().await;
        let (tap, _) = firemage_network::identifiers(&row.id)?;
        let pcap = monitoring.is_pcap().then(|| PcapConfig {
            path: self.pcap_path(&row.id, run.as_deref()),
            max_bytes: self.host.config().network_pcap_max_bytes(),
            full_payload: self.host.config().network_pcap_full(),
        });
        let (tx, rx) = tokio::sync::mpsc::channel(limits::CHANNEL);
        let config = SessionConfig {
            interface: tap,
            guests: net.addresses(),
            nflog_group: plan.rules.group,
            pcap,
            listeners,
        };
        let sink = Arc::new(firemage_netmon::Bounded::new(tx.clone()));
        let pcap = config.pcap.is_some();
        let session = firemage_runtime_host::spawn_blocking_operation(move || {
            firemage_netmon::Session::start_reserved(config, sink, plan.nflog)
        })
        .await??;
        let rows = firemage_queries::count_events_in_scope(
            self.host.db(),
            &row.owner_id,
            &row.id,
            run.as_deref(),
        )
        .await?;
        tracing::info!(
            nflog_group = plan.rules.group,
            pcap,
            reason = ?plan.reason,
            "network capture started"
        );
        let mut live = Live {
            rows,
            capped: rows >= self.host.config().network_max_rows(),
            nflog_unavailable: plan.nflog_unavailable,
            ..Default::default()
        };
        self.seed_capture_totals(&mut live, &row.owner_id, &row.id, run.as_deref())
            .await?;
        live.last = firemage_network::counter_offset(&row.id)?;
        let capture = Arc::new(Capture {
            websockets: Mutex::new(Default::default()),
            vm_id: row.id.clone(),
            owner: row.owner_id.clone(),
            run,
            guest: net
                .addresses()
                .first()
                .copied()
                .ok_or_else(|| anyhow::anyhow!("missing guest address"))?,
            level: monitoring.level,
            rules: plan.rules,
            session: Some(Arc::new(session)),
            tx,
            sink_dropped: AtomicU64::new(0),
            live: Arc::new(Mutex::new(live)),
            admission_closed: CancellationToken::new(),
            counter_read: tokio::sync::Mutex::new(()),
            checkpoint: tokio::sync::Mutex::new(()),
            stop_reason: Mutex::new(CaptureStopReason::default()),
            stop: CancellationToken::new(),
            writer: Mutex::new(None),
        });
        self.register_capture(capture, rx, plan.reason).await
    }

    /// Markers, writer task and registration; the caller holds the history lock through seeding.
    pub(crate) async fn register_capture(
        &self,
        capture: Arc<Capture>,
        rx: tokio::sync::mpsc::Receiver<firemage_wire::NetworkEvent>,
        reason: CaptureReason,
    ) -> anyhow::Result<()> {
        let mut first = Vec::new();
        if let Some(kind) = reason.marker(capture.is_persistent()) {
            first.push(marker(json!({"kind":kind})));
        }
        if capture.live()?.nflog_unavailable {
            first.push(marker(json!({"kind":"nflog-unavailable"})));
        }
        self.write_batch(&capture, first).await;
        let mut registry = self.capture_registry()?;
        {
            let mut handle = capture
                .writer
                .lock()
                .map_err(|_| anyhow::anyhow!("capture writer unavailable"))?;
            *handle = Some(self.spawn_writer(capture.clone(), rx));
        }
        registry.insert(capture.vm_id.clone(), capture);
        Ok(())
    }

    pub(super) fn capture_registry(
        &self,
    ) -> anyhow::Result<std::sync::MutexGuard<'_, std::collections::HashMap<String, Arc<Capture>>>>
    {
        self.captures
            .lock()
            .map_err(|_| anyhow::anyhow!("capture registry unavailable"))
    }

    pub(super) fn try_capture(&self, id: &str) -> anyhow::Result<Option<Arc<Capture>>> {
        Ok(self.capture_registry()?.get(id).cloned())
    }

    pub fn capture(&self, id: &str) -> Option<Arc<Capture>> {
        self.try_capture(id)
            .inspect_err(|error| tracing::warn!(%error, vm = id, "capture lookup failed"))
            .ok()
            .flatten()
    }
    /// Monitor rules to retain during policy replacement, with a persisted counter checkpoint.
    pub async fn monitor_rules_for_replace(&self, id: &str) -> Option<MonitorRules> {
        let _history = self.lock_network_history().await;
        let capture = self.capture(id)?;
        self.read_counters(&capture).await;
        if let Err(error) = self.persist_capture_totals(&capture).await {
            tracing::warn!(vm = id, "network capture checkpoint failed: {error}");
        }
        Some(capture.rules)
    }
    /// The Job run a capture belongs to: the active run inserted by `start_job`.
    pub async fn capture_run(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &firemage_wire::VmSpec,
    ) -> anyhow::Result<Option<String>> {
        if !spec.kind().is_job() {
            return Ok(None);
        }
        let run = firemage_queries::active_run(self.host.db(), &row.owner_id, &row.id)
            .await?
            .ok_or_else(|| {
                firemage_errors::conflict!("running Job has no active run for network capture")
            })?;
        Ok(Some(run.id))
    }
    pub async fn network_spec(
        &self,
        owner: &str,
        net: &NetworkAttachment,
    ) -> anyhow::Result<NetworkSpec> {
        let row = firemage_queries::network(self.host.db(), owner, &net.network).await?;
        Ok(serde_json::from_str(&row.spec)?)
    }
}
