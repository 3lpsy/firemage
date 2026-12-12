use crate::{VmLogLayer, VmLogSink, VmScopeFilter};
use firemage_wire_vm_log::{VmId, VmLogRecord, VmLogSource};
use std::sync::{Arc, Mutex, Once, PoisonError};
use tracing::{
    Event, Metadata, Subscriber, span,
    subscriber::{DefaultGuard, Interest},
};
use tracing_subscriber::{Layer, layer::SubscriberExt};

/// What `record` routed so far, in order, as `(vm, record)` pairs.
#[derive(Clone, Default)]
pub struct Recorded(Arc<Mutex<Vec<(VmId, VmLogRecord)>>>);

impl Recorded {
    pub fn records(&self) -> Vec<(VmId, VmLogRecord)> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The records routed to `vm`, as `(source, message)`, for compact assertions.
    pub fn for_vm(&self, vm: &str) -> Vec<(VmLogSource, String)> {
        self.records()
            .into_iter()
            .filter(|(id, _)| id.as_str() == vm)
            .map(|(_, record)| (record.source, record.message))
            .collect()
    }
}

impl VmLogSink for Recorded {
    fn append(&self, vm: &VmId, record: VmLogRecord) -> std::io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((vm.clone(), record));
        Ok(())
    }
}

/// Routes this thread's VM events into the returned recorder until the guard drops; a
/// `#[tokio::test]` on the current-thread runtime also covers the tasks it spawns.
pub fn record() -> (DefaultGuard, Recorded) {
    static FALLBACK: Once = Once::new();
    // Fails harmlessly when the process already has a global subscriber.
    FALLBACK.call_once(|| {
        let _ = tracing::subscriber::set_global_default(Undecided);
    });
    let recorded = Recorded::default();
    let subscriber = tracing_subscriber::registry()
        .with(VmLogLayer::with_sink(Arc::new(recorded.clone())).with_filter(VmScopeFilter));
    (tracing::subscriber::set_default(subscriber), recorded)
}

/// The global default for threads without a recorder. tracing caches each call site's interest
/// process-wide, and the no-op default caches `never` when another thread reaches it first.
struct Undecided;

impl Subscriber for Undecided {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        false
    }
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, _: &Event<'_>) {}
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}
