use crate::{VM_FIELD, layer::Scope};
use tracing::{Event, Level, Metadata, Subscriber, subscriber::Interest};
use tracing_subscriber::{
    layer::{Context, Filter},
    registry::LookupSpan,
};

/// The VM log's own filter, independent of the process's: Firemage callsites at debug and
/// above, and only events and spans that carry a `vm` field or run inside a span tied to a VM.
#[derive(Clone, Copy, Debug, Default)]
pub struct VmScopeFilter;

impl VmScopeFilter {
    fn is_candidate(metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::DEBUG && metadata.target().starts_with("firemage")
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Filter<S> for VmScopeFilter {
    fn enabled(&self, metadata: &Metadata<'_>, context: &Context<'_, S>) -> bool {
        if !Self::is_candidate(metadata) {
            return false;
        }
        if metadata.fields().field(VM_FIELD).is_some() {
            return true;
        }
        // An event may name an explicit parent, which only `event_enabled` can see.
        if metadata.is_event() {
            return true;
        }
        context
            .lookup_current()
            .is_some_and(|span| is_tied(span.scope()))
    }

    fn event_enabled(&self, event: &Event<'_>, context: &Context<'_, S>) -> bool {
        event.metadata().fields().field(VM_FIELD).is_some()
            || context
                .event_span(event)
                .is_some_and(|span| is_tied(span.scope()))
    }

    fn callsite_enabled(&self, metadata: &'static Metadata<'static>) -> Interest {
        if !Self::is_candidate(metadata) {
            Interest::never()
        } else if metadata.fields().field(VM_FIELD).is_some() {
            Interest::always()
        } else {
            Interest::sometimes()
        }
    }
}

/// The context only sees spans this filter enabled, each of which holds a `Scope`.
fn is_tied<'a, S: LookupSpan<'a>>(mut scope: tracing_subscriber::registry::Scope<'a, S>) -> bool {
    scope.any(|span| span.extensions().get::<Scope>().is_some_and(Scope::is_tied))
}
