use std::{
    io,
    sync::{Arc, Mutex, Once, PoisonError},
};
use tracing::{
    Event, Level, Metadata, Subscriber, span,
    subscriber::{DefaultGuard, Interest},
};
use tracing_subscriber::{filter::LevelFilter, fmt::MakeWriter, layer::SubscriberExt};

/// Text captured by `capture`, unscrubbed so tests see exactly what call sites logged.
#[derive(Clone, Default)]
pub struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Routes this thread's events at `level` and above into the returned buffer until the guard
/// drops, behind the same secret-target cap as the daemon. Tests that check what a daemon logs
/// at its default level use `Level::INFO`.
pub fn capture(level: Level) -> (DefaultGuard, Captured) {
    static FALLBACK: Once = Once::new();
    // Fails harmlessly when the process already has a global subscriber.
    FALLBACK.call_once(|| {
        let _ = tracing::subscriber::set_global_default(Undecided);
    });
    let captured = Captured::default();
    let subscriber = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .without_time()
                .with_ansi(false)
                .with_writer(captured.clone()),
        )
        .with(LevelFilter::from_level(level))
        .with(crate::filter::secret_cap());
    (tracing::subscriber::set_default(subscriber), captured)
}

/// The global default for threads without a capture. tracing caches each call site's interest
/// process-wide, and the no-op default caches `never` when another thread reaches a call site
/// first, which hides it from every capture.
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
