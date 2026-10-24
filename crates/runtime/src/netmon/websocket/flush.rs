use super::super::capture::Capture;
use crate::Runtime;
use firemage_queries::WebSocketWrite;

impl Runtime {
    /// Coalesces cumulative snapshots; existing rows receive final updates even after the row cap.
    pub(crate) async fn flush_websockets(&self, capture: &Capture) {
        let batch: Vec<_> = capture
            .websockets
            .lock()
            .expect("WebSocket sessions")
            .iter()
            .filter(|(_, snapshot)| snapshot.dirty)
            .map(|(id, snapshot)| {
                (
                    id.clone(),
                    snapshot.event.clone(),
                    snapshot.session.revision,
                    snapshot.persisted,
                )
            })
            .collect();
        for (id, event, revision, persisted) in batch {
            let can_insert = {
                let live = capture.live.lock().expect("capture totals");
                !live.capped && live.rows < self.config.network_max_rows()
            };
            let result = firemage_queries::write_websocket_event(
                &self.db,
                &capture.owner,
                &capture.vm_id,
                capture.run.as_deref(),
                &event,
                !persisted && can_insert,
            )
            .await;
            let outcome = match result {
                Ok(outcome) => outcome,
                Err(error) => {
                    tracing::warn!(vm = %capture.vm_id, "WebSocket event write failed: {error}");
                    continue;
                }
            };
            if outcome == WebSocketWrite::Inserted {
                capture.live.lock().expect("capture totals").rows += 1;
            }
            let mut sessions = capture.websockets.lock().expect("WebSocket sessions");
            let Some(snapshot) = sessions.get_mut(&id) else {
                continue;
            };
            if outcome == WebSocketWrite::Ignored && !persisted {
                sessions.remove(&id);
                capture
                    .sink_dropped
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                continue;
            }
            snapshot.persisted = true;
            if snapshot.session.revision == revision {
                if snapshot.session.is_terminal() {
                    sessions.remove(&id);
                } else {
                    snapshot.dirty = false;
                }
            }
        }
    }
}
