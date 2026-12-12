use std::time::SystemTime;

use opentelemetry::trace::{Span, SpanKind, Status, Tracer};
use opentelemetry::{Context, KeyValue, global};

use super::Unit;
use crate::operation::SCOPE;
use crate::outbound::DESTINATION_ATTRIBUTE;

impl Unit {
    /// Records a unit that ran from `started` until now, for work that learns only at its end
    /// whether it was worth a span, such as a poll that changed something. It has no children
    /// and logs no line; its owner reports a failure.
    pub fn record(self, started: SystemTime, is_failed: bool) {
        let ended = SystemTime::now();
        let tracer = global::tracer(SCOPE);
        let mut attributes = self.attributes;
        let kind = match self.operation.destination() {
            Some(destination) => {
                attributes.push(KeyValue::new(DESTINATION_ATTRIBUTE, destination));
                SpanKind::Client
            }
            None => SpanKind::Internal,
        };
        let mut span = tracer
            .span_builder(self.operation.name())
            .with_kind(kind)
            .with_start_time(started.min(ended))
            .with_attributes(attributes)
            .start_with_context(&tracer, &Context::current());
        if is_failed {
            span.set_attribute(KeyValue::new("error.type", "operation.failed"));
            span.set_status(Status::error("operation.failed"));
        }
        span.end_with_timestamp(ended);
    }
}
