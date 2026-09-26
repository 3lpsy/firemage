use super::capture::CaptureActive;
use crate::Runtime;
use firemage_orm::vms;
use firemage_wire::{
    NetworkClearResult, NetworkEventFilter, NetworkEventList, NetworkSummary, NetworkTraffic,
    RunState, VmSpec,
};

/// Read and clear API shared by the server routes and the CLI's direct arm. Every method
/// resolves the VM under `owner` first, so a foreign id is "not found".
impl Runtime {
    /// The run a read targets: the named one, a Job's latest, or none for a Persistent VM.
    async fn scope(&self, row: &vms::Model, run: Option<&str>) -> anyhow::Result<Option<String>> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if !spec.kind().is_job() {
            anyhow::ensure!(run.is_none(), "Persistent VMs have no runs");
            return Ok(None);
        }
        match run {
            Some(run) => Ok(Some(
                firemage_queries::run(&self.db, &row.owner_id, &row.id, run)
                    .await?
                    .id,
            )),
            None => Ok(firemage_queries::runs(&self.db, &row.owner_id, &row.id)
                .await?
                .into_iter()
                .next()
                .map(|run| run.id)),
        }
    }
    pub async fn network_events(
        &self,
        owner: &str,
        id: &str,
        filter: &NetworkEventFilter,
    ) -> anyhow::Result<NetworkEventList> {
        filter.validate()?;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let mut filter = filter.clone();
        filter.run = self.scope(&row, filter.run.as_deref()).await?;
        if filter.run.is_none() && serde_json::from_str::<VmSpec>(&row.spec)?.kind().is_job() {
            return Ok(NetworkEventList::default());
        }
        firemage_queries::network_events(&self.db, owner, id, &filter).await
    }
    /// Stored totals plus, while capturing, the live session and rule counters.
    pub async fn network_summary(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<NetworkSummary> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let scope = self.scope(&row, run).await?;
        let mut summary = if scope.is_none() && spec.kind().is_job() {
            NetworkSummary::default()
        } else {
            firemage_queries::network_summary(&self.db, owner, id, scope.as_deref()).await?
        };
        summary.enabled = !spec.monitoring.is_off();
        summary.level = summary.enabled.then_some(spec.monitoring.level);
        summary.row_cap = self.config.network_max_rows();
        summary.pcap_cap = self.config.network_pcap_max_bytes();
        summary.pcap_bytes = self.pcap_bytes(id, scope.as_deref());
        if let Some(net) = &spec.network
            && let Ok(network) = self.network_spec(owner, net).await
        {
            summary.policy = serde_json::to_value(&network.policy)?["mode"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
        }
        let capture = self.capture(id).filter(|capture| capture.run == scope);
        if let Some(capture) = capture {
            let live = capture.live();
            summary.active = true;
            summary.enabled = true;
            summary.level = Some(capture.level);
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
    /// Clears one run or a Persistent VM's history and pcap; refused while that scope is live.
    pub async fn clear_network(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<NetworkClearResult> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let _guard = self.lock(id).await;
        let scope = if spec.kind().is_job() {
            let run = run.map(str::to_owned);
            if let Some(run_id) = &run {
                let run = firemage_queries::run(&self.db, owner, id, run_id).await?;
                if !RunState::parse(&run.state).is_terminal() {
                    return Err(CaptureActive.into());
                }
            } else if firemage_queries::active_run(&self.db, owner, id)
                .await?
                .is_some()
            {
                return Err(CaptureActive.into());
            }
            run
        } else {
            anyhow::ensure!(run.is_none(), "Persistent VMs have no runs");
            if self.capture(id).is_some() {
                return Err(CaptureActive.into());
            }
            None
        };
        let deleted = if spec.kind().is_job() && scope.is_none() {
            // A Job without a run selector clears every finished run.
            firemage_queries::delete_vm_events(&self.db, owner, id).await?
        } else {
            firemage_queries::delete_events(&self.db, owner, id, scope.as_deref()).await?
        };
        let mut pcap_removed = self.remove_pcap(id, scope.as_deref());
        if spec.kind().is_job() && scope.is_none() {
            for run in firemage_queries::runs(&self.db, owner, id).await? {
                pcap_removed |= self.remove_pcap(id, Some(&run.id));
                firemage_queries::set_run_network_totals(&self.db, &run.id, 0, 0).await?;
            }
        } else if let Some(run) = &scope {
            firemage_queries::set_run_network_totals(&self.db, run, 0, 0).await?;
        }
        Ok(NetworkClearResult {
            deleted,
            pcap_removed,
        })
    }
    /// Administrator clear: every row, plus the pcap of every VM that is not capturing.
    pub async fn clear_all_network_events(&self) -> anyhow::Result<u64> {
        let deleted = firemage_queries::delete_all_events(&self.db).await?;
        for row in firemage_queries::vms(&self.db, None).await? {
            if self.capture(&row.id).is_some() {
                continue;
            }
            self.remove_pcap(&row.id, None);
            for run in firemage_queries::runs(&self.db, &row.owner_id, &row.id).await? {
                self.remove_pcap(&row.id, Some(&run.id));
                firemage_queries::set_run_network_totals(&self.db, &run.id, 0, 0).await?;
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
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let scope = self.scope(&row, run).await?;
        if let Some(session) = self.capture(id).and_then(|c| c.session.clone()) {
            session.flush_pcap();
        }
        match firemage_netmon::pcap::MergedPcap::open(&self.pcap_path(id, scope.as_deref())) {
            Ok(merged) => Ok(Some(merged)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
    /// Per-network aggregate over the VMs `owner` may see (`None` = every owner).
    pub async fn network_traffic(
        &self,
        owner: Option<&str>,
        name: &str,
        since: i64,
        until: i64,
    ) -> anyhow::Result<NetworkTraffic> {
        let network = self.network_row(owner, name).await?;
        let vms: Vec<(String, String)> = firemage_queries::vms(&self.db, owner)
            .await?
            .into_iter()
            .filter(|row| {
                serde_json::from_str::<VmSpec>(&row.spec).is_ok_and(|spec| {
                    spec.network
                        .as_ref()
                        .is_some_and(|net| net.network == network.id)
                })
            })
            .map(|row| (row.id, row.name))
            .collect();
        let (vms, top_destinations, denied) =
            firemage_queries::network_traffic(&self.db, &vms, since, until).await?;
        Ok(NetworkTraffic {
            network: network.name,
            since,
            until,
            vms,
            top_destinations,
            denied,
        })
    }
}
