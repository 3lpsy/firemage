//! Optional export of traces over OTLP/HTTP. Off unless `telemetry.tracing` turns it on: then
//! the spans `firemage-trace-context` names leave through one bounded queue, and nothing else.

mod body;
mod context;
mod dns;
mod executor;
mod headers;
mod http;
mod outage;
mod policy;
mod processor;
mod runtime;
mod transport;
mod worker;

pub use http::{LocalSocketPeer, REQUEST_SPAN, trace_request};
pub use processor::{Statistics, StatisticsSnapshot};
pub use runtime::TracingRuntime;

#[cfg(test)]
mod tests;
