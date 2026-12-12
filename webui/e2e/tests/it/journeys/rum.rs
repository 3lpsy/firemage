use crate::support::Harness;
use anyhow::{Result, ensure};
use serde_json::Value;
use std::time::Duration;
use thirtyfour::prelude::*;

/// Bound SDK delivery, including the failed request's low-priority performance observer callback.
const RESOURCE_DEADLINE: Duration = Duration::from_secs(30);

/// Hide the page so the SDK flushes now. It ignores untrusted DOM events, as a script's are, unless they carry its
/// marker.
const FLUSH: &str = r#"
const done = arguments[arguments.length - 1];
Object.defineProperty(document, 'visibilityState', {configurable: true, get: () => 'hidden'});
const hidden = new Event('visibilitychange', {bubbles: true});
hidden.__ooIsTrusted = true;
document.dispatchEvent(hidden);
setTimeout(async () => {
    const texts = await Promise.all(window.__rum.map(b => typeof b === 'string' ? b : new Response(b).text()));
    done(texts.join('\n'));
}, 500);
"#;

/// Flushes the SDK and returns every batch it has sent so far, raw and parsed.
async fn capture(h: &Harness) -> Result<(String, Vec<Value>)> {
    let captured = h
        .driver
        .execute_async(FLUSH, vec![])
        .await?
        .json()
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let events = captured
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    Ok((captured, events))
}

/// The resource event of the journey's failed download, its ordinary query kept and its credential redacted.
fn is_failed_download(event: &Value) -> bool {
    event["type"] == "resource"
        && event["resource"]["status_code"] == 400
        && event["resource"]["url"].as_str().is_some_and(|url| {
            url.ends_with("/files/download?inode=visible-fetch&token=[redacted]")
        })
}

/// The journey's uncaught error, its message kept and its credential redacted.
fn is_runtime_error(event: &Value) -> bool {
    event["type"] == "error"
        && event["error"]["source"] == "source"
        && event["context"]["error_kind"] == "uncaught"
        && event["error"]["message"].as_str().is_some_and(|message| {
            message.contains("/v1/secrets?search=visible-error&token=[redacted]")
        })
}

/// Every URL-bearing field the scrub redacts, and the error text.
fn url_fields(event: &Value) -> Vec<String> {
    let mut fields: Vec<&Value> = [
        "/view/url",
        "/view/referrer",
        "/resource/url",
        "/error/resource/url",
        "/error/message",
        "/error/stack",
        "/view/performance/lcp/resource_url",
    ]
    .iter()
    .filter_map(|path| event.pointer(path))
    .collect();
    for script in event
        .pointer("/long_task/scripts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        fields.extend(
            ["source_url", "invoker"]
                .iter()
                .filter_map(|key| script.get(*key)),
        );
    }
    fields
        .iter()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// With RUM on, the SDK's batches carry routes, queries and error text with credentials redacted, the user's UUID
/// alone, and click names from `data-rum-action`, else the clicked element's redacted text.
pub async fn rum(h: &Harness) -> Result<()> {
    h.driver
        .execute(include_str!("rum_fixture.js"), vec![])
        .await?;
    h.login("admin").await?;
    // The SDK exposes its init options even when init fails; an internal context exists only once it runs.
    h.wait_js(
        "String(Boolean(window.O2_RUM && window.O2_RUM.getInternalContext()))",
        "true",
    )
    .await?;
    h.element(By::Css("[data-rum-action='sidebar'] nav button"))
        .await?
        .click()
        .await?;
    h.driver
        .execute(
            r#"document.body.insertAdjacentHTML('beforeend',
                '<p id="rum-probe" style="position:fixed;top:0;left:0;z-index:99999;padding:8px">probe text</p>');"#,
            vec![],
        )
        .await?;
    h.element(By::Id("rum-probe")).await?.click().await?;
    // Chromium records a fetch's timing entry, which the SDK turns into a resource event, only once the body is read.
    // The error is dispatched: a throw from WebDriver's injected script reaches `onerror` muted as "Script error.".
    h.driver
        .execute(
            r#"history.pushState(null, '', '/host?search=visible-search&token=secret-search');
            window.dispatchEvent(new PopStateEvent('popstate'));
            fetch('/v1/vms/00000000-0000-4000-8000-000000000000/files/download?inode=visible-fetch&token=secret-fetch').then(r => r.text());
            console.error('lookup failed for /v1/secrets?search=visible-console');
            const error = new Error('lookup failed for /v1/secrets?search=visible-error&token=secret-error');
            setTimeout(() => window.dispatchEvent(new ErrorEvent('error', { error, message: error.message })), 0);"#,
            vec![],
        )
        .await?;
    let user = h
        .driver
        .execute_async(
            "const done = arguments[arguments.length - 1];
             fetch('/v1/browser/session').then(r => r.json()).then(s => done(s.user.id));",
            vec![],
        )
        .await?
        .json()
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let deadline = tokio::time::Instant::now() + RESOURCE_DEADLINE;
    let (captured, events) = loop {
        let (captured, events) = capture(h).await?;
        if events.iter().any(is_failed_download) && events.iter().any(is_runtime_error)
            || tokio::time::Instant::now() >= deadline
        {
            break (captured, events);
        }
    };

    ensure!(
        !captured.contains("secret-"),
        "a credential reached a batch:\n{captured}"
    );
    ensure!(
        events.iter().any(is_failed_download),
        "no resource event for the failed download in:\n{captured}"
    );
    ensure!(
        events.iter().any(is_runtime_error),
        "no runtime error with its message in:\n{captured}"
    );
    for kind in ["view", "action", "resource", "error"] {
        ensure!(
            events.iter().any(|event| event["type"] == kind),
            "no {kind} event in:\n{captured}"
        );
    }
    for event in &events {
        ensure!(
            event["error"]["source"] != "console",
            "a console error copy reached a batch"
        );
        for field in url_fields(event) {
            ensure!(!field.contains("secret-"), "credential in {field}");
        }
        if let Some(usr) = event.get("usr") {
            ensure!(
                usr == &serde_json::json!({"id": user}),
                "usr carries more than the id: {usr}"
            );
        }
    }
    ensure!(
        events
            .iter()
            .filter_map(|event| event.pointer("/view/url")?.as_str())
            .any(|url| url.ends_with("/host?search=visible-search&token=[redacted]")),
        "the path route and its ordinary query were not kept"
    );
    let names: Vec<&str> = events
        .iter()
        .filter_map(|event| event.pointer("/action/target/name")?.as_str())
        .collect();
    ensure!(
        names.contains(&"sidebar") && names.contains(&"probe text"),
        "the marked click and the unmarked click's text: {names:?}"
    );
    Ok(())
}
