use super::fixtures::Server;
use axum::{Router, http::StatusCode, routing::get};
use firemage_trace_context::{CapturedSpan, Operation, Unit, captured_spans};

const VM: &str = "6b1f9a52-1d0e-4c55-9f43-2f1d7f0c9a10";

// A registry call is a client span under the unit that needed it, and one line that
// names the registry's host but never the repository.
#[tokio::test]
async fn a_refused_manifest_is_a_failed_registry_call_under_its_image_fetch() {
    let server = Server::start(Router::new().route(
        "/v2/test/image/manifests/latest",
        get(|| async { (StatusCode::SERVICE_UNAVAILABLE, "busy") }),
    ))
    .await;
    let (_cache, mut pull) = server.pull(":latest");
    let (_guard, lines) = firemage_logging::capture(tracing::Level::DEBUG);
    captured_spans();
    let fetched = Unit::new(Operation::ImageFetch)
        .with_vm(VM)
        .run_result(pull.manifest())
        .await;
    assert!(fetched.is_err());
    let spans = captured_spans();
    let is_ours = |span: &&CapturedSpan| {
        span.attributes.get("firemage.vm_id").map(String::as_str) == Some(VM)
    };
    let [fetch] = &spans
        .iter()
        .filter(|span| span.name == "image.fetch" && is_ours(span))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one fetch is one unit: {spans:?}");
    };
    assert_eq!(fetch.error.as_deref(), Some("operation.failed"));
    let calls: Vec<_> = spans
        .iter()
        .filter(|span| span.parent_span_id == fetch.span_id)
        .collect();
    assert!(!calls.is_empty(), "{spans:?}");
    for call in &calls {
        assert_eq!(call.name, "registry.manifest");
        assert_eq!(call.trace_id, fetch.trace_id);
        assert_eq!(call.attributes["firemage.destination"], "registry");
        assert_eq!(call.attributes["http.response.status_code"], "503");
    }
    // The refusal fails the call that reads the document; a probe answered 503 only says so.
    assert!(
        calls
            .iter()
            .any(|call| call.error.as_deref() == Some("operation.failed"))
    );
    let text = lines.text();
    let failed: Vec<_> = text
        .lines()
        .filter(|line| line.contains("outbound call failed"))
        .collect();
    assert_eq!(failed.len(), calls.len(), "{text}");
    let host = server.origin.trim_start_matches("https://");
    for line in failed {
        assert!(line.contains(&fetch.trace_id), "{line}");
        assert!(line.contains("op=\"registry.manifest\""), "{line}");
        assert!(line.contains("status=503"), "{line}");
        assert!(
            line.contains(host.split(':').next().unwrap_or(host)),
            "{line}"
        );
        assert!(
            !line.contains("test/image") && !line.contains("busy"),
            "{line}"
        );
    }
}
