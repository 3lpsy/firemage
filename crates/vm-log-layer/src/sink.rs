use firemage_wire_vm_log::{VmId, VmLogRecord};
use std::{
    io,
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::{Duration, Instant},
};

/// Where routed records go. `append` assigns the sequence number and must not log.
pub trait VmLogSink: Send + Sync {
    fn append(&self, vm: &VmId, record: VmLogRecord) -> io::Result<()>;
}

static SINK: RwLock<Option<Arc<dyn VmLogSink>>> = RwLock::new(None);
static REPORTED: Mutex<Option<Instant>> = Mutex::new(None);
const REPORT_EVERY: Duration = Duration::from_secs(60);

/// Starts routing every process-wide VM event to `sink`; the server calls it once its store
/// is open. Events before it are not kept.
pub fn attach(sink: Arc<dyn VmLogSink>) {
    *SINK.write().unwrap_or_else(PoisonError::into_inner) = Some(sink);
}

pub fn detach() {
    *SINK.write().unwrap_or_else(PoisonError::into_inner) = None;
}

pub(crate) fn global() -> Option<Arc<dyn VmLogSink>> {
    SINK.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// A failing sink reaches stderr at most once a minute, never through tracing: the event
/// would route back into the same sink.
pub(crate) fn report(error: &io::Error) {
    let mut reported = REPORTED.lock().unwrap_or_else(PoisonError::into_inner);
    if reported.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
        *reported = Some(Instant::now());
        eprintln!("warning: cannot write VM log: {error}");
    }
}
