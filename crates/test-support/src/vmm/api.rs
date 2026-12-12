use super::http::{self, Reply};
use crate::process::{exit_after, is_flag, option, signal};
use anyhow::{Context, ensure};
use serde_json::json;
use std::{io::BufRead, os::unix::net::UnixListener, process::ExitCode, time::Duration};

/// `vmm-api CONFIG STATE [--gate] --api-sock SOCKET`: serves CONFIG, reread per request so tests
/// can change it, at `/vm/config` and STATE elsewhere. `--gate` holds `/actions` until stdin
/// says `continue`, then reports `Running`.
pub fn api(args: &[String]) -> anyhow::Result<ExitCode> {
    let (config, state) = args
        .first()
        .zip(args.get(1))
        .context("vmm-api needs CONFIG and STATE")?;
    let mut state = state.clone();
    let is_gated = is_flag(args, "--gate");
    exit_after(Duration::from_secs(120));
    let listener = UnixListener::bind(option(args, "--api-sock")?)?;
    signal("ready")?;
    http::serve(listener, |request| {
        if is_gated && request.path == "/actions" {
            signal("starting")?;
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            ensure!(line.trim() == "continue", "gate released with {line:?}");
            state = "Running".into();
        }
        Ok(Reply::ok(if request.path == "/vm/config" {
            serde_json::from_slice(&std::fs::read(config)?)?
        } else {
            json!({"state": state})
        }))
    })
}
