use std::fmt::Display;
use std::future::Future;
use std::sync::Arc;

use opentelemetry::context::FutureExt;
use opentelemetry::trace::{SpanKind, TraceContextExt, Tracer};
use opentelemetry::{Context, KeyValue, global};
use tracing::Instrument;

use crate::closing::Completion;
use crate::note::{MOUNT_ATTRIBUTE, VM_ATTRIBUTE, is_plain_id};
use crate::operation::{Operation, SCOPE};
use crate::outbound::{DESTINATION_ATTRIBUTE, ITEMS_ATTRIBUTE, MAX_ITEMS, Noted, NotedHandle};
use crate::statements::count_statements;

mod blocking;
mod recorded;

/// The background job a unit ran for.
pub const JOB_ATTRIBUTE: &str = "firemage.job";

/// One traced unit of work: a span named by its `Operation`, with at most the attributes
/// below. A value that is not a plain id is left out.
#[derive(Debug, Clone)]
pub struct Unit {
    operation: Operation,
    attributes: Vec<KeyValue>,
    /// What the unit's log lines carry besides `op`.
    run_id: Option<String>,
}

impl Unit {
    pub fn new(operation: Operation) -> Self {
        Self {
            operation,
            attributes: Vec::new(),
            run_id: None,
        }
    }

    fn with(mut self, key: &'static str, value: &str) -> Self {
        if is_plain_id(value) {
            self.attributes.push(KeyValue::new(key, value.to_owned()));
        }
        self
    }

    /// The VM the unit works on. Its lines already carry `vm` from the span around them.
    pub fn with_vm(self, vm_id: &str) -> Self {
        self.with(VM_ATTRIBUTE, vm_id)
    }

    /// The mount the unit serves, for work that belongs to no one VM.
    pub fn with_mount(self, mount_id: &str) -> Self {
        self.with(MOUNT_ATTRIBUTE, mount_id)
    }

    pub fn with_job(self, job: &'static str) -> Self {
        self.with(JOB_ATTRIBUTE, job)
    }

    /// Names one run of background work on its log lines (`run_id`), so they can be found
    /// together with trace export off. It rides on no span.
    pub fn with_run(mut self, run_id: &str) -> Self {
        if is_plain_id(run_id) {
            self.run_id = Some(run_id.to_owned());
        }
        self
    }

    /// How many things the unit carries, such as the layers of one image.
    pub fn with_items(mut self, count: usize) -> Self {
        let count = i64::try_from(count).unwrap_or(MAX_ITEMS).min(MAX_ITEMS);
        self.attributes.push(KeyValue::new(ITEMS_ATTRIBUTE, count));
        self
    }

    /// The `tracing` span every line inside the unit inherits its fields from.
    fn local_span(&self, context: &Context) -> tracing::Span {
        let local = tracing::info_span!(
            "operation",
            op = self.operation.name(),
            trace_id = tracing::field::Empty,
            run_id = tracing::field::Empty,
        );
        let span = context.span();
        let ids = span.span_context();
        if ids.is_valid() {
            local.record("trace_id", ids.trace_id().to_string().as_str());
        }
        if let Some(run_id) = &self.run_id {
            local.record("run_id", run_id.as_str());
        }
        local
    }

    fn start(&self) -> Completion {
        let tracer = global::tracer(SCOPE);
        let kind = if self.operation.is_outbound() {
            SpanKind::Client
        } else {
            SpanKind::Internal
        };
        let mut attributes = self.attributes.clone();
        if let Some(destination) = self.operation.destination() {
            attributes.push(KeyValue::new(DESTINATION_ATTRIBUTE, destination));
        }
        let span = tracer
            .span_builder(self.operation.name())
            .with_kind(kind)
            .with_attributes(attributes)
            .start(&tracer);
        let mut context = Context::current_with_span(span);
        let noted = self
            .operation
            .is_outbound()
            .then(|| Arc::new(Noted::default()));
        if let Some(noted) = &noted {
            context = context.with_value(NotedHandle(Arc::clone(noted)));
        }
        let local = self.local_span(&context);
        Completion::new(self.operation, context, local, noted)
    }

    /// Runs a unit that cannot fail. The work is boxed at once: wrapped by value, a large
    /// future would be carried several times over in its caller's.
    pub fn run<F: Future>(self, future: F) -> impl Future<Output = F::Output> {
        let future = Box::pin(future);
        async move {
            let completion = self.start();
            let counted = count_statements(future).with_context(completion.context.clone());
            let (output, db) = counted.instrument(completion.local.clone()).await;
            completion.finish(None, db);
            output
        }
    }

    /// Runs a unit whose `Err` marks the span failed and is said on the unit's line. Boxed
    /// as `run` boxes.
    pub fn run_result<F, T, E>(self, future: F) -> impl Future<Output = Result<T, E>>
    where
        F: Future<Output = Result<T, E>>,
        E: Display,
    {
        let future = Box::pin(future);
        async move {
            let completion = self.start();
            let counted = count_statements(future).with_context(completion.context.clone());
            let (result, db) = counted.instrument(completion.local.clone()).await;
            // The alternate form keeps the causes of an error type that prints them.
            let error = result.as_ref().err().map(|error| format!("{error:#}"));
            completion.finish(error.as_deref(), db);
            result
        }
    }

    /// As `run_result`, but the closing line says only `reason(&error)`: for an error whose
    /// text can hold a URL, a path, an object key, a token or a guest's output.
    pub fn run_reported<F, T, E>(
        self,
        future: F,
        reason: fn(&E) -> &'static str,
    ) -> impl Future<Output = Result<T, E>>
    where
        F: Future<Output = Result<T, E>>,
    {
        let future = Box::pin(future);
        async move {
            let completion = self.start();
            let counted = count_statements(future).with_context(completion.context.clone());
            let (result, db) = counted.instrument(completion.local.clone()).await;
            completion.finish(result.as_ref().err().map(reason), db);
            result
        }
    }
}

/// A span around a unit that cannot fail.
pub fn operation<F: Future>(name: Operation, future: F) -> impl Future<Output = F::Output> {
    Unit::new(name).run(future)
}

/// A span around a unit; `Err` marks it failed.
pub fn operation_result<F, T, E>(name: Operation, future: F) -> impl Future<Output = Result<T, E>>
where
    F: Future<Output = Result<T, E>>,
    E: Display,
{
    Unit::new(name).run_result(future)
}

/// Keeps the current trace context, and the log span that carries its ids, on a future that
/// is spawned or polled elsewhere.
pub fn in_current_context<F: Future>(future: F) -> impl Future<Output = F::Output> {
    tracing::Instrument::in_current_span(future.with_current_context())
}

/// Keeps the current trace context, and the log span that carries its fields, on work handed to
/// a blocking thread (`spawn_blocking`), which inherits neither.
pub fn in_current_context_blocking<F: FnOnce() -> R, R>(work: F) -> impl FnOnce() -> R {
    let context = Context::current();
    let span = tracing::Span::current();
    move || {
        let _attached = context.attach();
        let _entered = span.enter();
        work()
    }
}
