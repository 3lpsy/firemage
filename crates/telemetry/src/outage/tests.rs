use std::time::Duration;

use opentelemetry_sdk::error::OTelSdkError;
use tracing::Level;

use super::Outage;

#[test]
fn an_outage_is_a_few_lines_that_say_where_why_and_how_much() {
    let (_guard, captured) = firemage_logging::capture(Level::INFO);
    let mut outage = Outage::default();
    // Nothing was lost, so there is nothing to recover from.
    outage.exported("collector.example");
    let refused = OTelSdkError::InternalFailure("the collector answered 503".to_owned());
    for _ in 0..9 {
        outage.failed("collector.example", &refused, 32);
    }
    outage.failed(
        "collector.example",
        &OTelSdkError::Timeout(Duration::from_secs(2)),
        4,
    );
    assert_eq!(outage.failed_batches(), 10);
    outage.exported("collector.example");
    outage.exported("collector.example");
    let text = captured.text();
    let lines: Vec<&str> = text.lines().map(str::trim_start).collect();
    // Batches 1, 2, 4 and 8 of ten are said, then the recovery, once.
    let said: Vec<(&str, bool, &str)> = lines
        .iter()
        .map(|line| {
            let level = line.split_whitespace().next().unwrap_or_default();
            let failed = line
                .split_whitespace()
                .find(|part| part.starts_with("failed_batches="))
                .unwrap_or_default();
            (level, line.contains("Telemetry export failed"), failed)
        })
        .collect();
    assert_eq!(
        said,
        vec![
            ("WARN", true, "failed_batches=1"),
            ("WARN", true, "failed_batches=2"),
            ("WARN", true, "failed_batches=4"),
            ("WARN", true, "failed_batches=8"),
            ("INFO", false, "failed_batches=10"),
        ],
        "{text}"
    );
    assert!(lines[4].contains("Telemetry export recovered"), "{text}");
    assert!(
        lines[0].contains("endpoint_host=\"collector.example\""),
        "{text}"
    );
    assert!(
        lines[0].contains("reason=the collector answered 503"),
        "{text}"
    );
    assert!(lines[0].contains("dropped_spans=32"), "{text}");
    assert!(lines[4].contains("dropped_spans=292"), "{text}");
    assert_eq!(outage.failed_batches(), 0);
}
