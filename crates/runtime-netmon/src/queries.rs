use super::capture::CaptureActive;
use crate::Netmon;
use firemage_orm::vms;
use firemage_wire::{NetworkClearResult, NetworkSummary, RunState, VmSpec};

/// Read and clear API shared by the server routes and the CLI's direct arm. Every method
/// resolves the VM under `owner` first, so a foreign id is "not found".
impl Netmon<'_> {
    /// The run a read targets: the named one, a Job's latest, or none for a Persistent VM.
    pub(super) async fn scope(
        &self,
        row: &vms::Model,
        run: Option<&str>,
    ) -> anyhow::Result<Option<String>> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if !spec.kind().is_job() {
            firemage_errors::ensure_valid!(run.is_none(), "Persistent VMs have no runs");
            return Ok(None);
        }
        match run {
            Some(run) => Ok(Some(
                firemage_queries::run(self.host.db(), &row.owner_id, &row.id, run)
                    .await?
                    .id,
            )),
            None => Ok(
                firemage_queries::runs(self.host.db(), &row.owner_id, &row.id)
                    .await?
                    .into_iter()
                    .next()
                    .map(|run| run.id),
            ),
        }
    }
    /// Stored totals plus, while capturing, the live session and rule counters.
    pub async fn network_summary(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<NetworkSummary> {
        let row = firemage_queries::vm(self.host.db(), owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let scope = self.scope(&row, run).await?;
        let mut summary = if scope.is_none() && spec.kind().is_job() {
            NetworkSummary::default()
        } else {
            firemage_queries::network_summary(self.host.db(), owner, id, scope.as_deref()).await?
        };
        let mut monitoring = spec.monitoring.clone();
        if let Some(run_id) = &scope {
            let run = firemage_queries::run(self.host.db(), owner, id, run_id).await?;
            monitoring = firemage_queries::run_monitoring(&run)?;
        }
        summary.enabled = !monitoring.is_off();
        summary.level = summary.enabled.then_some(monitoring.level);
        summary.row_cap = self.host.config().network_max_rows();
        summary.pcap_cap = self.host.config().network_pcap_max_bytes();
        summary.pcap_bytes = self.pcap_bytes(id, scope.as_deref());
        if let Some(net) = &spec.network
            && let Ok(network) = self.network_spec(owner, net).await
        {
            summary.policy = serde_json::to_value(&network.policy)?["mode"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
        }
        let capture = self.try_capture(id)?.filter(|capture| capture.run == scope);
        if let Some(capture) = capture {
            let live = capture.live()?;
            summary.active = !capture.admission_closed.is_cancelled();
            if summary.active {
                summary.enabled = true;
                summary.level = Some(capture.level);
            }
            summary.rows = summary.rows.max(live.rows);
            summary.pcap_bytes = summary.pcap_bytes.max(capture.pcap_bytes());
            summary.allowed_bytes = summary
                .allowed_bytes
                .max(live.stats.bytes_in + live.stats.bytes_out);
            summary.denied_packets = summary.denied_packets.max(live.stats.denied_packets);
            summary.denied_bytes = summary.denied_bytes.max(live.stats.denied_bytes);
            summary.rule_counters = live
                .counters
                .iter()
                .map(|(label, counter)| firemage_wire::RuleCounter {
                    label: label.clone(),
                    packets: counter.packets,
                    bytes: counter.bytes,
                })
                .collect();
            let denied_counted = live.counters.get("denied").map_or(0, |c| c.packets);
            summary.detail = Some(serde_json::json!({
                "capped": live.capped,
                "dropped": live.dropped,
                "sampled": live.stats.sampled,
                "nflog": !live.nflog_unavailable,
                "unlogged": denied_counted.saturating_sub(live.stats.denied_packets),
            }));
        }
        Ok(summary)
    }
    /// Clears scoped history and pcap; refuses active runs and overlapping retained captures.
    pub async fn clear_network(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<NetworkClearResult> {
        let row = firemage_queries::vm(self.host.db(), owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let _guard = self.host.lock(id).await;
        let _history = self.lock_network_history().await;
        let scope = if spec.kind().is_job() {
            let run = run.map(str::to_owned);
            if let Some(run_id) = &run {
                let run = firemage_queries::run(self.host.db(), owner, id, run_id).await?;
                if !RunState::parse(&run.state).is_terminal() {
                    return Err(CaptureActive.into());
                }
            } else if firemage_queries::active_run(self.host.db(), owner, id)
                .await?
                .is_some()
            {
                return Err(CaptureActive.into());
            }
            run
        } else {
            firemage_errors::ensure_valid!(run.is_none(), "Persistent VMs have no runs");
            None
        };
        // A failed final checkpoint keeps a stopped capture registered for retry.
        if self
            .try_capture(id)?
            .is_some_and(|capture| scope.is_none() || capture.run == scope)
        {
            return Err(CaptureActive.into());
        }
        let deleted = if spec.kind().is_job() && scope.is_none() {
            // A Job without a run selector clears every finished run.
            firemage_queries::delete_vm_events(self.host.db(), owner, id).await?
        } else {
            firemage_queries::delete_events(self.host.db(), owner, id, scope.as_deref()).await?
        };
        let mut pcap_removed = self.remove_pcap(id, scope.as_deref());
        if spec.kind().is_job() && scope.is_none() {
            for run in firemage_queries::runs(self.host.db(), owner, id).await? {
                pcap_removed |= self.remove_pcap(id, Some(&run.id));
                firemage_queries::set_run_network_totals(self.host.db(), &run.id, 0, 0).await?;
            }
        } else if let Some(run) = &scope {
            firemage_queries::set_run_network_totals(self.host.db(), run, 0, 0).await?;
        }
        Ok(NetworkClearResult {
            deleted,
            pcap_removed,
        })
    }
    /// Administrator clear of all history and pcaps; refused until every capture has drained.
    pub async fn clear_all_network_events(&self) -> anyhow::Result<u64> {
        let _history = self.lock_network_history().await;
        if !self.capture_registry()?.is_empty() {
            return Err(CaptureActive.into());
        }
        let deleted = firemage_queries::delete_all_events(self.host.db()).await?;
        for row in firemage_queries::vms(self.host.db(), None).await? {
            self.remove_pcap(&row.id, None);
            for run in firemage_queries::runs(self.host.db(), &row.owner_id, &row.id).await? {
                self.remove_pcap(&row.id, Some(&run.id));
                firemage_queries::set_run_network_totals(self.host.db(), &run.id, 0, 0).await?;
            }
        }
        Ok(deleted)
    }
    /// Merged pcap stream of a scope, `None` when nothing was captured.
    pub async fn network_pcap(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<Option<firemage_netmon::pcap::MergedPcap>> {
        let row = firemage_queries::vm(self.host.db(), owner, id).await?;
        let scope = self.scope(&row, run).await?;
        if let Some(session) = self.try_capture(id)?.and_then(|c| c.session.clone()) {
            session.flush_pcap();
        }
        match firemage_netmon::pcap::MergedPcap::open(&self.pcap_path(id, scope.as_deref())) {
            Ok(merged) => Ok(Some(merged)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}
