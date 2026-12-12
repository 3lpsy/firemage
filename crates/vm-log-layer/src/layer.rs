use crate::{
    VmLogSink, VmScopeFilter,
    fields::{Fields, MAX_FIELDS},
    sink, source_for_target,
};
use firemage_wire_vm_log::{VmId, VmLogLevel, VmLogRecord, VmLogSource};
use std::{cell::Cell, collections::BTreeMap, sync::Arc};
use tracing::{
    Event, Level, Subscriber,
    span::{Attributes, Id, Record},
};
use tracing_subscriber::{Layer, filter::Filtered, layer::Context, registry::LookupSpan};

thread_local! {
    static APPENDING: Cell<bool> = const { Cell::new(false) };
}

/// What a span contributes to the events inside it, kept in its extensions.
pub(crate) struct Scope {
    vms: Vec<VmId>,
    source: Option<VmLogSource>,
    values: Vec<(&'static str, String)>,
}

impl Scope {
    pub(crate) fn is_tied(&self) -> bool {
        !self.vms.is_empty()
    }

    fn update(&mut self, fields: Fields) {
        if !fields.vms.is_empty() {
            self.vms = fields.vms;
        }
        self.source = fields.source.or(self.source);
        for (key, value) in fields.values {
            match self.values.iter_mut().find(|(name, _)| *name == key) {
                Some(entry) => entry.1 = value,
                None => self.values.push((key, value)),
            }
        }
    }
}

/// Copies VM events into a sink: the process-wide one `attach` sets, or a fixed one.
pub struct VmLogLayer {
    sink: Option<Arc<dyn VmLogSink>>,
}

impl VmLogLayer {
    /// Writes to `sink` regardless of `attach`; for tests and embedders with their own store.
    pub fn with_sink(sink: Arc<dyn VmLogSink>) -> Self {
        Self { sink: Some(sink) }
    }

    fn sink(&self) -> Option<Arc<dyn VmLogSink>> {
        self.sink.clone().or_else(sink::global)
    }
}

/// The process-wide layer behind its own filter, for `firemage_logging::init`.
pub fn layer<S: Subscriber + for<'a> LookupSpan<'a>>() -> Filtered<VmLogLayer, VmScopeFilter, S> {
    VmLogLayer { sink: None }.with_filter(VmScopeFilter)
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for VmLogLayer {
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut scope = Scope {
            vms: Vec::new(),
            source: None,
            values: Vec::new(),
        };
        scope.update(fields);
        span.extensions_mut().insert(scope);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, context: Context<'_, S>) {
        let Some(span) = context.span(id) else {
            return;
        };
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(scope) = span.extensions_mut().get_mut::<Scope>() {
            scope.update(fields);
        }
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        if APPENDING.with(Cell::get) {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        if fields.is_opted_out {
            return;
        }
        let mut vms = std::mem::take(&mut fields.vms);
        let mut source = fields.source;
        let mut values = BTreeMap::new();
        // Leaf to root: the nearest span wins for the VM and source; event fields win overall.
        if let Some(scope) = context.event_scope(event) {
            for span in scope {
                let extensions = span.extensions();
                let Some(span_scope) = extensions.get::<Scope>() else {
                    continue;
                };
                if vms.is_empty() {
                    vms.clone_from(&span_scope.vms);
                }
                source = source.or(span_scope.source);
                for (key, value) in &span_scope.values {
                    if values.len() < MAX_FIELDS {
                        values.entry(*key).or_insert_with(|| value.clone());
                    }
                }
            }
        }
        if vms.is_empty() {
            return;
        }
        let Some(sink) = self.sink() else {
            return;
        };
        let metadata = event.metadata();
        for (key, value) in fields.values {
            if values.len() < MAX_FIELDS || values.contains_key(key) {
                values.insert(key, value);
            }
        }
        let record = VmLogRecord {
            seq: 0,
            at: now_ms(),
            level: level(*metadata.level()),
            source: source
                .or_else(|| source_for_target(metadata.target()))
                .unwrap_or(VmLogSource::Lifecycle),
            message: scrub(fields.message.unwrap_or_default()),
            fields: values
                .into_iter()
                .map(|(key, value)| {
                    let value = if is_secret_field(key) {
                        firemage_redact::MASK.to_owned()
                    } else {
                        scrub(value)
                    };
                    (key.to_owned(), value)
                })
                .collect(),
        };
        APPENDING.with(|flag| flag.set(true));
        for vm in &vms {
            if let Err(error) = sink.append(vm, record.clone()) {
                sink::report(&error);
            }
        }
        APPENDING.with(|flag| flag.set(false));
    }
}

fn level(level: Level) -> VmLogLevel {
    match level {
        Level::ERROR => VmLogLevel::Error,
        Level::WARN => VmLogLevel::Warn,
        Level::INFO => VmLogLevel::Info,
        _ => VmLogLevel::Debug,
    }
}

/// A field named for a credential (`token`, `password`, `api_key`, `client_secret`) is masked whole,
/// since VM owners read this log and the shape scrub cannot know a bare value is secret.
pub(crate) fn is_secret_field(name: &str) -> bool {
    const SECRET: [&str; 9] = [
        "token",
        "secret",
        "password",
        "passwd",
        "passphrase",
        "credential",
        "cookie",
        "authorization",
        "signature",
    ];
    const KEY_OWNERS: [&str; 5] = ["api", "private", "access", "signing", "secret"];
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    match words.as_slice() {
        [.., last] if SECRET.contains(&last.as_str()) => true,
        [.., owner, last] => last == "key" && KEY_OWNERS.contains(&owner.as_str()),
        _ => false,
    }
}

fn scrub(text: String) -> String {
    match firemage_redact::scrub(&text) {
        std::borrow::Cow::Borrowed(_) => text,
        std::borrow::Cow::Owned(scrubbed) => scrubbed,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}
