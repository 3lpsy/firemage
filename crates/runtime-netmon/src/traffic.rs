use crate::Netmon;
use firemage_orm::vms;
use firemage_wire::{NetworkTraffic, RunState, TrafficRun, VmSpec, VmTraffic};

impl Netmon<'_> {
    /// Per-network aggregate over the VMs `owner` may see (`None` = every owner).
    pub async fn network_traffic(
        &self,
        owner: Option<&str>,
        name: &str,
        since: i64,
        until: i64,
    ) -> anyhow::Result<NetworkTraffic> {
        let network = self.host.network_row(owner, name).await?;
        let rows: Vec<(vms::Model, VmSpec)> = firemage_queries::vms(self.host.db(), owner)
            .await?
            .into_iter()
            .filter_map(|row| {
                let spec = serde_json::from_str::<VmSpec>(&row.spec).ok()?;
                let attached = spec.network.as_ref()?.network == network.id;
                attached.then_some((row, spec))
            })
            .collect();
        let ids: Vec<(String, String)> = rows
            .iter()
            .map(|(row, _)| (row.id.clone(), row.name.clone()))
            .collect();
        let (mut vms, top_destinations, denied) =
            firemage_queries::network_traffic(self.host.db(), &ids, since, until).await?;
        // Totals come back in the order of `ids`, one per VM.
        for (traffic, (row, spec)) in vms.iter_mut().zip(&rows) {
            self.describe(traffic, row, spec).await?;
        }
        Ok(NetworkTraffic {
            network: network.name,
            since,
            until,
            vms,
            top_destinations,
            denied,
        })
    }

    /// Adds a Job's latest run and the monitoring level that run, or the VM, records at.
    async fn describe(
        &self,
        traffic: &mut VmTraffic,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let mut monitoring = spec.monitoring.clone();
        if spec.kind().is_job()
            && let Some(run) = firemage_queries::runs(self.host.db(), &row.owner_id, &row.id)
                .await?
                .into_iter()
                .next()
        {
            // A run from before per-run monitoring has no record; the VM's setting stands in.
            if let Ok(effective) = firemage_queries::run_monitoring(&run) {
                monitoring = effective;
            }
            traffic.run = Some(TrafficRun {
                number: u32::try_from(run.number).unwrap_or_default(),
                state: RunState::parse(&run.state),
            });
        }
        traffic.monitoring = (!monitoring.is_off()).then_some(monitoring.level);
        Ok(())
    }
}
