use crate::Profile;
use tracing_subscriber::{
    EnvFilter,
    filter::{LevelFilter, Targets},
};

/// Noisy dependencies, capped at warn.
const QUIET: [&str; 8] = [
    "sqlx",
    "sea_orm",
    "reqwest",
    "tower",
    "tower_http",
    "mio",
    "want",
    "zbus",
];
/// Dependencies that warn on a peer's protocol errors; capped at error so a client or TLS
/// scanner cannot fill the warn stream.
const PEER: [&str; 6] = [
    "rustls",
    "tokio_rustls",
    "hyper",
    "hyper_util",
    "h2",
    "axum_server",
];
/// Dependencies that log signed requests, frame payloads, rejected bodies, cookies, plaintext
/// connections or SQL bound values (sea-orm's trace spans) at debug and trace. Held at warn by
/// a second filter that `RUST_LOG` cannot override; targets match by prefix.
const SECRET: [&str; 9] = [
    "aws_sigv4",
    "aws_smithy",
    "tungstenite",
    "tokio_tungstenite",
    "axum::rejection",
    "sea_orm::database",
    "sea_orm::driver",
    "reqwest::connect::verbose",
    "cookie_store",
];

/// Relayed worker lines; the worker's own filter already applied the level.
pub(crate) const RELAY_TARGET: &str = "firemage::worker";
/// Fatal errors and panics: printed to stderr directly, so the stderr layer skips them.
pub(crate) const FATAL_TARGET: &str = "firemage::fatal";
/// Workers ignore a longer `FIREMAGE_WORKER_LOG`.
const WORKER_MAX: usize = 1024;

/// `<level>,<quiet>=<cap>,<peer>=<cap>,firemage::worker=<relay>,<RUST_LOG>`. A later directive
/// for the same target wins, so `RUST_LOG` refines the defaults instead of replacing them.
pub(crate) fn directives(profile: Profile, rust_log: Option<&str>) -> String {
    let rust_log = rust_log.map(str::trim).filter(|value| !value.is_empty());
    let rust_log = rust_log.filter(|value| match parse(value) {
        Ok(_) => true,
        Err(error) => {
            eprintln!("warning: ignoring invalid RUST_LOG: {error}");
            false
        }
    });
    let level = rust_log.and_then(bare_level).unwrap_or(profile.level());
    let quiet = level.min(LevelFilter::WARN);
    let peer = level.min(LevelFilter::ERROR);
    let relay = if level == LevelFilter::OFF {
        LevelFilter::OFF
    } else {
        LevelFilter::TRACE
    };
    let mut directives = level.to_string();
    for target in QUIET {
        directives.push_str(&format!(",{target}={quiet}"));
    }
    for target in PEER {
        directives.push_str(&format!(",{target}={peer}"));
    }
    directives.push_str(&format!(",{RELAY_TARGET}={relay}"));
    if let Some(rust_log) = rust_log {
        directives.push(',');
        directives.push_str(rust_log);
    }
    directives
}

/// The last bare level in `RUST_LOG` (`debug` in `debug,hyper=info`).
fn bare_level(rust_log: &str) -> Option<LevelFilter> {
    rust_log
        .split(',')
        .map(str::trim)
        .filter(|directive| !directive.contains(['=', '[']))
        .filter_map(|directive| directive.parse().ok())
        .next_back()
}

pub(crate) fn parse(directives: &str) -> Result<EnvFilter, tracing_subscriber::filter::ParseError> {
    EnvFilter::builder().with_regex(false).parse(directives)
}

/// The worker's filter from `FIREMAGE_WORKER_LOG`; missing, oversized or invalid means warn.
pub(crate) fn worker_filter(value: Option<&str>) -> EnvFilter {
    value
        .filter(|value| value.len() <= WORKER_MAX)
        .and_then(|value| parse(value).ok())
        .unwrap_or_else(|| EnvFilter::new("warn"))
}

/// The cap on secret-bearing dependencies, installed beside the `EnvFilter` in every process.
pub(crate) fn secret_cap() -> Targets {
    SECRET.iter().fold(
        Targets::new().with_default(LevelFilter::TRACE),
        |targets, target| targets.with_target(*target, LevelFilter::WARN),
    )
}

#[cfg(test)]
#[path = "tests/filter_tests.rs"]
mod tests;
