//! The one line a unit logs when it ends, read back through the logging crate's capture.

use std::time::Duration;

use tracing::Level;

use crate::{
    Operation, Unit, note_peer, note_resends, note_status, note_upstream_code, operation_result,
    set_slow_outbound_threshold, slow_outbound_threshold, traceparent,
};

// The slow threshold is one setting for the process, so tests that read a line wait in turn.
static LINES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim_start).collect()
}

#[tokio::test]
async fn a_failed_outbound_call_is_one_warning_with_what_it_noted() {
    let _turn = LINES.lock().await;
    let (_guard, captured) = firemage_logging::capture(Level::DEBUG);
    let failed: Result<(), &str> = Unit::new(Operation::RegistryManifest)
        .with_run("run-1")
        .run_result(async {
            note_peer(
                "registry.example:8443",
                Some("/v2/library/alpine/manifests/3"),
            );
            note_status(503);
            note_resends(2);
            note_upstream_code("TOOMANYREQUESTS");
            Err("the registry answered 503")
        })
        .await;
    assert!(failed.is_err());
    let text = captured.text();
    let [line] = lines(&text)[..] else {
        panic!("one call is one line: {text}");
    };
    assert!(line.starts_with("WARN"), "{line}");
    for part in [
        "outbound call failed",
        "op=\"registry.manifest\"",
        "run_id=\"run-1\"",
        "destination=\"registry\"",
        "peer_host=\"registry.example:8443\"",
        "peer_path=\"/v2/library/alpine/manifests/3\"",
        "upstream_code=\"TOOMANYREQUESTS\"",
        "error=\"the registry answered 503\"",
        "status=503",
        "attempts=3",
    ] {
        assert!(line.contains(part), "{part} missing from {line}");
    }
    // No provider is installed, so there is no trace to name.
    assert!(!line.contains("trace_id"), "{line}");
}

#[tokio::test]
async fn an_answered_outbound_call_is_one_debug_line_and_a_refusal_a_warning() {
    let _turn = LINES.lock().await;
    let (_guard, captured) = firemage_logging::capture(Level::DEBUG);
    let answered: Result<u16, &str> = operation_result(Operation::HttpDownload, async {
        note_peer("assets.example", None);
        note_status(200);
        Ok(200)
    })
    .await;
    assert_eq!(answered, Ok(200));
    // The call itself returned, but a redirect is no answer.
    let redirected: Result<u16, &str> = operation_result(Operation::HttpDownload, async {
        note_status(307);
        Ok(307)
    })
    .await;
    assert_eq!(redirected, Ok(307));
    let text = captured.text();
    let [fine, refused] = lines(&text)[..] else {
        panic!("two calls are two lines: {text}");
    };
    assert!(fine.starts_with("DEBUG") && fine.contains("outbound call finished"));
    assert!(fine.contains("attempts=1"), "{fine}");
    assert!(refused.starts_with("WARN") && refused.contains("outbound call failed"));
    assert!(refused.contains("status=307") && refused.contains("destination=\"http\""));
    assert!(!refused.contains("error="), "{refused}");
}

#[tokio::test]
async fn a_peer_with_a_credential_or_a_query_is_never_on_the_line() {
    let _turn = LINES.lock().await;
    let (_guard, captured) = firemage_logging::capture(Level::DEBUG);
    Unit::new(Operation::HttpDownload)
        .run(async {
            // Userinfo is no host, and a query is no path.
            note_peer("planted-user:planted-pass@assets.example", Some("/a"));
            note_status(200);
        })
        .await;
    Unit::new(Operation::HttpDownload)
        .run(async {
            note_peer("assets.example", Some("/file?token=planted-pass"));
            note_upstream_code("a message that quotes planted-pass");
            note_status(200);
        })
        .await;
    let text = captured.text();
    let [first, second] = lines(&text)[..] else {
        panic!("two calls are two lines: {text}");
    };
    assert!(!first.contains("peer_host"), "{first}");
    assert!(second.contains("peer_host=\"assets.example\""), "{second}");
    assert!(!second.contains("peer_path"), "{second}");
    assert!(!text.contains("planted"), "a secret was logged: {text}");
}

#[tokio::test]
async fn an_outbound_call_dropped_mid_flight_says_it_was_cancelled() {
    let _turn = LINES.lock().await;
    let (_guard, captured) = firemage_logging::capture(Level::DEBUG);
    let call = Unit::new(Operation::StorageGet).run(async {
        note_peer("bucket.example", None);
        std::future::pending::<()>().await;
    });
    // The deadline of a request drops its work the same way.
    let waited = tokio::time::timeout(Duration::from_millis(20), call).await;
    assert!(waited.is_err());
    let text = captured.text();
    let [line] = lines(&text)[..] else {
        panic!("one call is one line: {text}");
    };
    assert!(line.starts_with("WARN") && line.contains("outbound call cancelled"));
    assert!(line.contains("op=\"s3.get\"") && line.contains("peer_host=\"bucket.example\""));
}

#[tokio::test]
async fn a_slow_outbound_call_is_warned_about_above_the_threshold_only() {
    let _turn = LINES.lock().await;
    let (_guard, captured) = firemage_logging::capture(Level::DEBUG);
    let before = slow_outbound_threshold();
    set_slow_outbound_threshold(Duration::from_millis(5));
    let slow_call = async {
        note_status(200);
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    Unit::new(Operation::OidcToken).run(slow_call).await;
    set_slow_outbound_threshold(Duration::ZERO);
    let unjudged_call = async {
        note_status(200);
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    Unit::new(Operation::OidcToken).run(unjudged_call).await;
    set_slow_outbound_threshold(before);
    let text = captured.text();
    let [slow, unjudged] = lines(&text)[..] else {
        panic!("two calls are two lines: {text}");
    };
    assert!(slow.starts_with("WARN") && slow.contains("slow outbound call"));
    assert!(slow.contains("slow_outbound_ms=5"), "{slow}");
    assert!(unjudged.contains("outbound call finished"), "{unjudged}");
}

#[tokio::test]
async fn work_inside_the_process_keeps_its_debug_line_and_names_its_run() {
    let _turn = LINES.lock().await;
    let (_guard, captured) = firemage_logging::capture(Level::DEBUG);
    Unit::new(Operation::WorkerLogPrune)
        .with_run("run-7")
        .run(async {
            tracing::info!(count = 0_u64, "pruned");
        })
        .await;
    let text = captured.text();
    let [inside, closing] = lines(&text)[..] else {
        panic!("the unit's own line follows what it logged: {text}");
    };
    assert!(inside.contains("op=\"worker.log_prune\"") && inside.contains("run_id=\"run-7\""));
    assert!(closing.starts_with("DEBUG") && closing.contains("operation finished"));
    assert!(closing.contains("failed=false"), "{closing}");
    // With no provider there is nothing to hand an upstream either.
    assert_eq!(traceparent(), None);
}

#[tokio::test]
async fn a_reported_failure_says_its_reason_and_never_the_error_text() {
    let _turn = LINES.lock().await;
    let (_guard, captured) = firemage_logging::capture(Level::DEBUG);
    let failed: Result<(), &str> = Unit::new(Operation::HttpDownload)
        .run_reported(
            async { Err("GET https://assets.example/a.img?token=secret failed") },
            |_| "download failed",
        )
        .await;
    assert!(failed.is_err());
    let text = captured.text();
    let [line] = lines(&text)[..] else {
        panic!("one call is one line: {text}");
    };
    assert!(line.contains("error=\"download failed\""), "{line}");
    assert!(
        !line.contains("token=secret") && !line.contains("https://"),
        "{line}"
    );
}
