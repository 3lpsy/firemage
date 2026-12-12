use super::*;
use crate::capture::Captured;
use tracing_subscriber::{fmt, layer::SubscriberExt};

/// What `emit` logs under `filter` plus the secret cap, as the daemon would filter it.
fn captured(filter: EnvFilter, emit: impl FnOnce()) -> String {
    let buffer = Captured::default();
    let subscriber = tracing_subscriber::registry()
        .with(
            fmt::layer()
                .without_time()
                .with_ansi(false)
                .with_writer(buffer.clone()),
        )
        .with(filter)
        .with(secret_cap());
    tracing::subscriber::with_default(subscriber, emit);
    buffer.text()
}

fn directed(profile: Profile, rust_log: Option<&str>) -> EnvFilter {
    parse(&directives(profile, rust_log)).unwrap()
}

#[test]
fn profiles_lead_and_rust_log_layers_on_top() {
    let server = directives(Profile::Server, None);
    assert!(server.starts_with("info,"), "{server}");
    for directive in ["sqlx=warn", "reqwest=warn", "hyper=error", "rustls=error"] {
        assert!(server.contains(directive), "{directive}: {server}");
    }
    assert!(server.ends_with("firemage::worker=trace"), "{server}");
    assert!(directives(Profile::Command, None).starts_with("warn,"));
    let text = captured(directed(Profile::Server, Some("debug,sqlx=debug")), || {
        tracing::debug!(target: "sqlx::query", "sqlx-debug");
        tracing::debug!(target: "hyper::proto", "hyper-debug");
        tracing::debug!(target: "firemage_runtime", "own-debug");
        tracing::warn!(target: "hyper::proto", "hyper-warn");
    });
    assert!(
        text.contains("sqlx-debug") && text.contains("own-debug"),
        "{text}"
    );
    assert!(
        !text.contains("hyper-debug") && !text.contains("hyper-warn"),
        "{text}"
    );
}

#[test]
fn lower_bare_levels_lower_the_caps_and_off_is_silent() {
    let error = directives(Profile::Server, Some("error"));
    assert!(
        error.contains("sqlx=error") && error.contains("hyper=error"),
        "{error}"
    );
    let off = directives(Profile::Server, Some("off"));
    assert!(
        off.contains("sqlx=off") && off.ends_with("firemage::worker=off,off"),
        "{off}"
    );
    let text = captured(directed(Profile::Server, Some("off")), || {
        tracing::error!(target: "firemage_runtime", "own-error");
        tracing::error!(target: "firemage::worker", "relayed-error");
    });
    assert!(text.is_empty(), "{text}");
}

#[test]
fn invalid_or_mistyped_rust_log_keeps_the_default_level() {
    let default = directives(Profile::Server, None);
    assert_eq!(
        directives(Profile::Server, Some("info,foo=verbose")),
        default
    );
    assert_eq!(directives(Profile::Server, Some("  ")), default);
    let typo = directives(Profile::Server, Some("verbose"));
    assert!(typo.starts_with("info,"), "{typo}");
    let text = captured(
        parse(&typo).unwrap(),
        || tracing::info!(target: "firemage_server", "still-logged"),
    );
    assert!(text.contains("still-logged"), "{text}");
}

#[test]
fn secret_bearing_targets_stay_capped_whatever_rust_log_says() {
    let filter = directed(
        Profile::Server,
        Some(
            "trace,aws_sigv4=trace,aws_smithy_runtime=trace,tungstenite=trace,sea_orm=trace,\
             [execute]=trace,sqlx=trace,reqwest=trace,cookie_store=trace",
        ),
    );
    let text = captured(filter, || {
        tracing::trace!(target: "aws_sigv4::http_request::sign", "signed-request");
        tracing::trace!(target: "aws_smithy_runtime::client", "smithy-trace");
        tracing::debug!(target: "tungstenite::protocol::frame", "frame-payload");
        tracing::debug!(target: "tokio_tungstenite::compat", "compat-payload");
        tracing::trace!(target: "axum::rejection", "rejected-body");
        tracing::trace!(target: "reqwest::connect::verbose", "plaintext-dump");
        tracing::debug!(target: "cookie_store::cookie_store", "set-cookie-value");
        // sea-orm's `#[instrument]` spans carry the statement with its bound values; a slow
        // pool acquire warns inside them by default.
        let span = tracing::trace_span!(target: "sea_orm::driver::sqlx_sqlite", "execute", stmt = "bound-value");
        span.in_scope(|| tracing::warn!(target: "sqlx::pool::acquire", "slow-acquire"));
        tracing::warn!(target: "aws_sigv4::http_request", "sigv4-warning");
        tracing::trace!(target: "firemage_outbound", "own-trace");
    });
    for hidden in [
        "signed-request",
        "smithy-trace",
        "frame-payload",
        "compat-payload",
        "rejected-body",
        "plaintext-dump",
        "set-cookie-value",
        "bound-value",
    ] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    assert!(
        text.contains("sigv4-warning") && text.contains("own-trace"),
        "{text}"
    );
    assert!(text.contains("slow-acquire"), "{text}");
}

#[test]
fn workers_fall_back_to_warn() {
    for value in [
        None,
        Some("info,foo=verbose".to_owned()),
        Some("info,".repeat(300)),
    ] {
        let text = captured(worker_filter(value.as_deref()), || {
            tracing::info!("worker-info");
            tracing::warn!("worker-warn");
        });
        assert!(
            !text.contains("worker-info") && text.contains("worker-warn"),
            "{text}"
        );
    }
    let text = captured(worker_filter(Some("info")), || {
        tracing::info!("worker-info")
    });
    assert!(text.contains("worker-info"), "{text}");
}
