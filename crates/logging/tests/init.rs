#![cfg(test)]

//! The global subscriber, the log file and the panic hook. Its own executable: it installs
//! process-wide state.
#![allow(unsafe_code)]
use firemage_logging::{Format, Profile, attach_file, init, report_fatal};
use std::{os::unix::fs::PermissionsExt, path::Path};

const SENTINEL: &str = "sentinel-0123456789abcdef";

#[test]
fn the_log_file_gets_events_panics_and_fatal_errors_scrubbed() {
    unsafe { std::env::remove_var("RUST_LOG") };
    init(Profile::Server);
    let directory = tempfile::tempdir().unwrap();
    assert!(attach_file(Path::new("relative.log"), Format::Text).is_err());
    assert!(attach_file(&directory.path().join("missing/firemage.log"), Format::Text).is_err());

    let text = directory.path().join("firemage.log");
    attach_file(&text, Format::Text).unwrap();
    tracing::info!(url = %format!("https://h.test/disk?sig={SENTINEL}"), "fetching");
    tracing::debug!("hidden-debug");
    let _ = std::panic::catch_unwind(|| panic!("boom-panic"));
    report_fatal(&anyhow::anyhow!("fatal-chain Bearer {SENTINEL}"));
    let content = std::fs::read_to_string(&text).unwrap();
    for expected in ["fetching", "sig=***", "boom-panic", "fatal-chain"] {
        assert!(content.contains(expected), "{expected}: {content}");
    }
    assert!(
        !content.contains(SENTINEL) && !content.contains("hidden-debug"),
        "{content}"
    );
    assert_eq!(
        std::fs::metadata(&text).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let json = directory.path().join("firemage.json");
    attach_file(&json, Format::Json).unwrap();
    let span = tracing::info_span!("http", id = 7_u64, route = "/v1/vms");
    span.in_scope(|| tracing::warn!(vm = "vm-1", "json-event\nsecond line"));
    let line = std::fs::read_to_string(&json).unwrap();
    assert_eq!(line.lines().count(), 1, "{line}");
    let event: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["message"], "json-event\nsecond line");
    assert_eq!(event["vm"], "vm-1");
    assert_eq!(event["span"]["route"], "/v1/vms");
    assert!(
        !std::fs::read_to_string(&text)
            .unwrap()
            .contains("json-event")
    );

    {
        use opentelemetry::{Context, trace::TraceContextExt};
        let parent = firemage_trace_context::parse_parent(
            "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        )
        .unwrap();
        let context = Context::new().with_remote_span_context(parent);
        let _guard = context.attach();
        tracing::info!(trace_id="spoofed", span_id="spoofed", trace_flags=99_u64, token=%format!("Bearer {SENTINEL}"), "correlated");
    }
    let content = std::fs::read_to_string(&json).unwrap();
    let event: serde_json::Value = serde_json::from_str(content.lines().last().unwrap()).unwrap();
    assert_eq!(event["trace_id"], "0123456789abcdef0123456789abcdef");
    assert_eq!(event["span_id"], "0123456789abcdef");
    assert_eq!(event["trace_flags"], 1);
    assert!(!content.contains(SENTINEL));
    tracing::info!(trace_id = "spoofed", span_id = "spoofed", "outside trace");
    let content = std::fs::read_to_string(&json).unwrap();
    let event: serde_json::Value = serde_json::from_str(content.lines().last().unwrap()).unwrap();
    assert!(event.get("trace_id").is_none());
    assert!(event.get("span_id").is_none());

    // The hook symbolizes a backtrace on the panicking thread, a 256 KiB relay thread included.
    let relay = std::thread::Builder::new().stack_size(256 * 1024);
    let survived = relay
        .spawn(|| std::panic::catch_unwind(|| panic!("relay-panic")).is_err())
        .unwrap()
        .join()
        .unwrap();
    assert!(survived);
    assert!(
        std::fs::read_to_string(&json)
            .unwrap()
            .contains("relay-panic")
    );
}
