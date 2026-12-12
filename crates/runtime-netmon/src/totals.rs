use super::capture::{Capture, Live};
use crate::Netmon;
use firemage_netmon::Stats;
use firemage_queries::CaptureTotals;
use firemage_wire::RuleCounter;

impl Netmon<'_> {
    pub(super) async fn seed_capture_totals(
        &self,
        live: &mut Live,
        owner: &str,
        vm: &str,
        run: Option<&str>,
    ) -> anyhow::Result<()> {
        let totals = firemage_queries::capture_totals(self.host.db(), owner, vm, run).await?;
        let totals = if totals.recorded {
            totals
        } else {
            let summary = firemage_queries::network_summary(self.host.db(), owner, vm, run).await?;
            CaptureTotals {
                allowed_bytes: summary.allowed_bytes,
                denied_bytes: summary.denied_bytes,
                denied_packets: summary.denied_packets,
                ..Default::default()
            }
        };
        live.base_stats = Stats {
            bytes_in: totals.allowed_bytes,
            denied_bytes: totals.denied_bytes,
            denied_packets: totals.denied_packets,
            ..Default::default()
        };
        live.stats = live.base_stats;
        live.counters = totals
            .rule_counters
            .into_iter()
            .map(|value| {
                (
                    value.label,
                    firemage_network::Counter {
                        packets: value.packets,
                        bytes: value.bytes,
                    },
                )
            })
            .collect();
        Ok(())
    }

    pub(super) async fn persist_capture_totals(&self, capture: &Capture) -> anyhow::Result<()> {
        let _guard = capture.checkpoint.lock().await;
        let live = capture.live()?;
        firemage_queries::save_capture_totals(
            self.host.db(),
            &capture.owner,
            &capture.vm_id,
            capture.run.as_deref(),
            CaptureTotals {
                allowed_bytes: live.stats.bytes_in.saturating_add(live.stats.bytes_out),
                denied_bytes: live.stats.denied_bytes,
                denied_packets: live.stats.denied_packets,
                rule_counters: live
                    .counters
                    .into_iter()
                    .map(|(label, counter)| RuleCounter {
                        label,
                        bytes: counter.bytes,
                        packets: counter.packets,
                    })
                    .collect(),
                recorded: true,
            },
        )
        .await
    }
}

pub(super) fn add_stats(base: Stats, current: Stats) -> Stats {
    Stats {
        packets: base.packets.saturating_add(current.packets),
        bytes_in: base.bytes_in.saturating_add(current.bytes_in),
        bytes_out: base.bytes_out.saturating_add(current.bytes_out),
        denied_packets: base.denied_packets.saturating_add(current.denied_packets),
        denied_bytes: base.denied_bytes.saturating_add(current.denied_bytes),
        sampled: base.sampled || current.sampled,
    }
}
