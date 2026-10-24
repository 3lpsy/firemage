use super::capture::{Capture, Live};
use crate::Runtime;
use firemage_wire::{NetworkEvent, NetworkEventKind, Verdict};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;

const FLUSH_ROWS: usize = 2000;
const COUNTER_TICKS: u32 = 5;

/// A marker row (boot, stop, caps, sampling, availability) with `detail.kind`.
pub(crate) fn marker(detail: serde_json::Value) -> NetworkEvent {
    NetworkEvent {
        id: 0,
        at: now_ms(),
        run: None,
        kind: NetworkEventKind::Marker,
        proto: None,
        src: None,
        src_port: None,
        dst: None,
        dst_port: None,
        host: None,
        method: None,
        path: None,
        status: None,
        rule: None,
        verdict: Verdict::Unknown,
        reason: None,
        bytes_in: 0,
        bytes_out: 0,
        duration_ms: None,
        headers: None,
        detail: Some(detail),
    }
}
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

impl Runtime {
    /// Drains the capture channel into SQLite once a second (at most 2000 rows per flush),
    /// writes cap and drop markers, and folds nft counter deltas into the live totals.
    pub(crate) fn spawn_writer(
        &self,
        capture: Arc<Capture>,
        mut rx: mpsc::Receiver<NetworkEvent>,
    ) -> tokio::task::JoinHandle<()> {
        let runtime = self.clone();
        tokio::spawn(async move {
            let mut ticks = 0u32;
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let stopping = tokio::select! {
                    _ = interval.tick() => false,
                    _ = capture.stop.cancelled() => true,
                };
                if let Some(session) = &capture.session {
                    session.flush_pcap();
                }
                let mut batch = Vec::with_capacity(FLUSH_ROWS.min(256));
                let limit = if stopping { usize::MAX } else { FLUSH_ROWS };
                while batch.len() < limit {
                    match rx.try_recv() {
                        Ok(event) => batch.push(event),
                        Err(_) => break,
                    }
                }
                let dropped = capture
                    .sink_dropped
                    .swap(0, std::sync::atomic::Ordering::Relaxed)
                    + capture.session.as_ref().map_or(0, |s| s.take_dropped());
                // Markers lead the batch so a row cap reached in this flush cannot hide them.
                if dropped > 0 {
                    capture.live.lock().expect("capture totals").dropped += dropped;
                    batch.insert(0, marker(json!({"kind":"dropped","n":dropped})));
                }
                if stopping {
                    let reason = *capture.stop_reason.lock().expect("capture stop reason");
                    if let Some(kind) = reason.marker(capture.is_persistent()) {
                        batch.push(marker(json!({"kind":kind})));
                    }
                }
                runtime.write_batch(&capture, batch).await;
                if stopping {
                    super::websocket::close(&capture);
                }
                runtime.flush_websockets(&capture).await;
                ticks += 1;
                if ticks.is_multiple_of(COUNTER_TICKS) || stopping {
                    runtime.read_counters(&capture).await;
                    if let Err(error) = runtime.persist_capture_totals(&capture).await {
                        tracing::warn!(vm = %capture.vm_id, "network capture checkpoint failed: {error}");
                    }
                }
                if stopping {
                    break;
                }
            }
        })
    }

    /// Inserts a batch under the row cap; the first row past the cap becomes a marker and
    /// later rows only count in memory.
    pub(crate) async fn write_batch(&self, capture: &Capture, batch: Vec<NetworkEvent>) {
        if batch.is_empty() {
            return;
        }
        let cap = self.config.network_max_rows();
        let (rows, capped) = {
            let live = capture.live.lock().expect("capture totals");
            (live.rows, live.capped)
        };
        let mut kept = Vec::new();
        let mut reached = false;
        for (i, event) in batch.into_iter().enumerate() {
            if capped {
                break;
            }
            if rows + i as u64 + 1 > cap {
                reached = true;
                break;
            }
            kept.push(event);
        }
        if reached {
            kept.push(marker(json!({"kind":"row-cap","cap":cap})));
        }
        let rows: anyhow::Result<Vec<_>> = kept
            .iter()
            .map(|event| {
                firemage_queries::event_row(
                    &capture.owner,
                    &capture.vm_id,
                    capture.run.as_deref(),
                    event,
                )
            })
            .collect();
        let inserted = match rows {
            Ok(rows) => firemage_queries::insert_events(&self.db, rows)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(vm = %capture.vm_id, "network event write failed: {error}");
                    0
                }),
            Err(error) => {
                tracing::warn!(vm = %capture.vm_id, "network event row rejected: {error}");
                0
            }
        };
        let mut live = capture.live.lock().expect("capture totals");
        live.rows += inserted;
        live.capped |= reached;
    }

    /// Reads cumulative rule counters, including the network layer's banked replacements.
    pub(crate) async fn read_counters(&self, capture: &Capture) {
        let _guard = capture.counter_read.lock().await;
        let Ok(reading) = firemage_network::counters(&capture.vm_id).await else {
            return;
        };
        let mut live = capture.live.lock().expect("capture totals");
        fold_counters(&mut live, reading);
    }
}

/// Adds `reading - last` per label to the accumulated totals; a reading below the previous
/// one means the table was replaced, so the whole reading is new.
pub(crate) fn fold_counters(
    live: &mut Live,
    reading: std::collections::BTreeMap<String, firemage_network::Counter>,
) {
    for (label, now) in reading {
        let last = live.last.get(&label).copied().unwrap_or_default();
        let delta = if now.packets >= last.packets && now.bytes >= last.bytes {
            firemage_network::Counter {
                packets: now.packets - last.packets,
                bytes: now.bytes - last.bytes,
            }
        } else {
            now
        };
        let total = live.counters.entry(label.clone()).or_default();
        total.packets += delta.packets;
        total.bytes += delta.bytes;
        live.last.insert(label, now);
    }
}
