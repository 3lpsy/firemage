use crate::{
    Format, Profile,
    file::{FileWriter, is_attached},
    filter::{self, FATAL_TARGET},
    stderr::{self, Mode, StderrWriter},
};
use std::sync::OnceLock;
use tracing::{Level, subscriber::Interest};
use tracing_subscriber::{
    Layer, Registry,
    field::RecordFields,
    filter::{dynamic_filter_fn, filter_fn},
    fmt::{
        self, FormatFields,
        format::{DefaultFields, Writer},
    },
    layer::SubscriberExt,
    util::SubscriberInitExt,
};

/// The effective directives, also handed to workers.
static DIRECTIVES: OnceLock<String> = OnceLock::new();

pub(crate) fn directives() -> Option<&'static str> {
    DIRECTIVES.get().map(String::as_str)
}

type Boxed = Box<dyn Layer<Registry> + Send + Sync>;

/// Installs the process subscriber: stderr now, a log file once `attach_file` names one, and a
/// panic hook. Idempotent; the first profile wins.
pub fn init(profile: Profile) {
    if DIRECTIVES.get().is_some() {
        return;
    }
    let directives = filter::directives(profile, std::env::var("RUST_LOG").ok().as_deref());
    let env =
        filter::parse(&directives).unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = DIRECTIVES.set(directives);
    let mode = stderr::detect();
    stderr::set_mode(mode);
    let layers = vec![
        stderr_layer(mode),
        file_layer(Format::Text),
        file_layer(Format::Json),
    ];
    // The sinks share the operator's filter; VM logs keep debug and above under their own.
    let _ = tracing_subscriber::registry()
        .with(layers.with_filter(env))
        .with(firemage_vm_log_layer::layer())
        .with(filter::secret_cap())
        .try_init();
    install_panic_hook(true);
}

pub(crate) fn stderr_layer(mode: Mode) -> Boxed {
    let skip_fatal = filter_fn(|meta| meta.target() != FATAL_TARGET);
    let layer = fmt::layer().with_writer(StderrWriter);
    match mode {
        Mode::Terminal => layer.with_ansi(true).with_filter(skip_fatal).boxed(),
        Mode::Plain => layer.with_ansi(false).with_filter(skip_fatal).boxed(),
        Mode::Journal | Mode::Worker => layer
            .without_time()
            .with_ansi(false)
            .with_filter(skip_fatal)
            .boxed(),
    }
}

/// A file layer formats only while its format is attached, so a detached file costs nothing.
fn file_layer(format: Format) -> Boxed {
    let attached = dynamic_filter_fn(move |_, _| is_attached(format))
        .with_callsite_filter(|_| Interest::sometimes());
    let layer = fmt::layer()
        .with_ansi(false)
        .with_writer(FileWriter(format))
        .log_internal_errors(false);
    match format {
        Format::Text => layer
            .fmt_fields(PlainFields::default())
            .with_filter(attached)
            .boxed(),
        Format::Json => layer
            .json()
            .event_format(crate::json::CorrelatedJson)
            .with_filter(attached)
            .boxed(),
    }
}

/// Default field formatting under its own type: fmt layers cache rendered span fields by
/// formatter type, and the file must not reuse the terminal's coloured rendering.
#[derive(Default)]
struct PlainFields(DefaultFields);

impl<'writer> FormatFields<'writer> for PlainFields {
    fn format_fields<R: RecordFields>(
        &self,
        writer: Writer<'writer>,
        fields: R,
    ) -> std::fmt::Result {
        self.0.format_fields(writer, fields)
    }
}

/// Reports a fatal error: `Error: <chain>` on stderr whatever the filter says, and an error event
/// for the log file. Callers exit non-zero afterwards.
pub fn report_fatal(error: &anyhow::Error) {
    let chain = format!("{error:#}");
    stderr::write_line(Level::ERROR, &format!("Error: {chain}"));
    tracing::error!(target: FATAL_TARGET, error = %chain, "command failed");
}

/// Panics reach stderr unfiltered and scrubbed, and the log file as an error event. Workers
/// skip the backtrace: symbolization needs files the sandbox does not have.
pub(crate) fn install_panic_hook(backtrace: bool) {
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let location = info
            .location()
            .map_or_else(|| "unknown location".to_owned(), ToString::to_string);
        let trace = if backtrace {
            format!("\n{}", std::backtrace::Backtrace::force_capture())
        } else {
            String::new()
        };
        stderr::write_line(
            Level::ERROR,
            &format!("panic at {location}: {message}{trace}"),
        );
        tracing::error!(target: FATAL_TARGET, %location, "panic: {message}{trace}");
    }));
}
