use super::state::Counts;
use firemage_hardware_broker::{HardwareActivity, HardwareSink};
use firemage_wire::HardwareEvent;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(super) struct EventWriter {
    sender: mpsc::Sender<HardwareEvent>,
    finish: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl EventWriter {
    pub fn new(db: firemage_queries::DatabaseConnection, owner: String) -> Self {
        let (sender, mut receive) = mpsc::channel::<HardwareEvent>(256);
        let finish = CancellationToken::new();
        let cancel = finish.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => { receive.close(); break; },
                    event = receive.recv() => {
                        let Some(event) = event else { return; };
                        let _ = firemage_queries::write_hardware_event(&db, &owner, &event).await;
                    }
                }
            }
            while let Some(event) = receive.recv().await {
                let _ = firemage_queries::write_hardware_event(&db, &owner, &event).await;
            }
        });
        Self {
            sender,
            finish,
            task: Some(task),
        }
    }
    pub async fn shutdown(mut self) {
        self.finish.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}
impl Drop for EventWriter {
    fn drop(&mut self) {
        self.finish.cancel();
    }
}

pub(super) struct Sink {
    vm: uuid::Uuid,
    run: Option<uuid::Uuid>,
    generation: u64,
    counts: super::state::DeviceCounts,
    sender: Option<mpsc::Sender<HardwareEvent>>,
    recording: Arc<AtomicBool>,
    denied: Mutex<Vec<(Denial, std::time::Instant)>>,
}
impl Sink {
    pub fn new(
        runtime: &crate::HardwareBroker<'_>,
        vm: uuid::Uuid,
        run: Option<uuid::Uuid>,
        generation: u64,
        writer: Option<&EventWriter>,
        recording: Arc<AtomicBool>,
    ) -> Self {
        Self {
            vm,
            run,
            generation,
            counts: runtime.hardware.device_counts.clone(),
            sender: writer.map(|writer| writer.sender.clone()),
            recording,
            denied: Default::default(),
        }
    }
    fn is_recordable(&self, activity: &HardwareActivity) -> bool {
        if activity.verdict == firemage_wire::HardwareVerdict::Allowed {
            return true;
        }
        let now = std::time::Instant::now();
        let Ok(mut denied) = self.denied.lock() else {
            return false;
        };
        denied.retain(|(_, at)| now.duration_since(*at).as_secs() < 1);
        let key = Denial {
            device: activity.device_id,
            method: activity.method,
            operation: activity.operation,
            verdict: activity.verdict,
        };
        if denied.len() >= 256 || denied.iter().any(|(old, _)| old == &key) {
            return false;
        }
        denied.push((key, now));
        true
    }
    fn device(&self, device: uuid::Uuid) -> Option<Arc<Counts>> {
        Some(
            self.counts
                .lock()
                .ok()?
                .entry((self.vm.to_string(), device))
                .or_default()
                .clone(),
        )
    }
}
impl HardwareSink for Sink {
    fn record(&self, activity: HardwareActivity) {
        if let Some(counts) = activity.device_id.and_then(|id| self.device(id)) {
            counts.up.fetch_add(activity.bytes_up, Ordering::Relaxed);
            counts
                .down
                .fetch_add(activity.bytes_down, Ordering::Relaxed);
        }
        if self.recording.load(Ordering::Acquire)
            && self.is_recordable(&activity)
            && let Some(sender) = &self.sender
        {
            let _ = sender.try_send(HardwareEvent {
                id: uuid::Uuid::new_v4(),
                vm_id: self.vm,
                run_id: self.run,
                device_id: activity.device_id,
                generation: self.generation,
                method: activity.method,
                operation: activity.operation,
                port: activity.port,
                verdict: activity.verdict,
                started_at_ms: activity.started_at_ms,
                duration_ms: activity.duration_ms,
                bytes_up: activity.bytes_up,
                bytes_down: activity.bytes_down,
                raw_usb: None,
            });
        }
    }
    fn opened(&self, device: uuid::Uuid) {
        if let Some(counts) = self.device(device) {
            counts.active.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn closed(&self, device: uuid::Uuid) {
        if let Some(counts) = self.device(device) {
            counts.active.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

#[derive(PartialEq, Eq)]
struct Denial {
    device: Option<uuid::Uuid>,
    method: firemage_wire::HardwareMethod,
    operation: firemage_wire::HardwareOperation,
    verdict: firemage_wire::HardwareVerdict,
}
