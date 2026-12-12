use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use opentelemetry::trace::Status;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SdkTracerProvider, SpanData, SpanExporter};

/// One ended span as a test reads it: ids in hex, attributes as text.
#[derive(Debug, Clone)]
pub struct CapturedSpan {
    pub name: String,
    pub trace_id: String,
    pub span_id: String,
    /// All zeros for a root.
    pub parent_span_id: String,
    pub attributes: BTreeMap<String, String>,
    /// The span's error status, when it ended failed or cancelled.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Exporter(Arc<Mutex<Vec<SpanData>>>);
impl SpanExporter for Exporter {
    async fn export(&self, spans: Vec<SpanData>) -> OTelSdkResult {
        if let Ok(mut kept) = self.0.lock() {
            kept.extend(spans);
        }
        Ok(())
    }
}

/// Installs, once per process, a global provider that keeps every ended span, and returns
/// the spans ended so far. Tests share it, so pick yours out by a unique attribute.
pub fn captured_spans() -> Vec<CapturedSpan> {
    static KEPT: OnceLock<Exporter> = OnceLock::new();
    let exporter = KEPT.get_or_init(|| {
        let exporter = Exporter::default();
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .build();
        opentelemetry::global::set_tracer_provider(provider);
        exporter
    });
    let Ok(kept) = exporter.0.lock() else {
        return Vec::new();
    };
    kept.iter().map(projected).collect()
}

fn projected(span: &SpanData) -> CapturedSpan {
    CapturedSpan {
        name: span.name.to_string(),
        trace_id: span.span_context.trace_id().to_string(),
        span_id: span.span_context.span_id().to_string(),
        parent_span_id: span.parent_span_id.to_string(),
        attributes: span
            .attributes
            .iter()
            .map(|pair| (pair.key.to_string(), pair.value.to_string()))
            .collect(),
        error: match &span.status {
            Status::Error { description } => Some(description.to_string()),
            _ => None,
        },
    }
}
