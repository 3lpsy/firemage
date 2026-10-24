use crate::{filter, init, stderr};
use std::process::ExitCode;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

/// Carries the parent's directives into a sandbox that clears the environment.
pub const WORKER_ENV: &str = "FIREMAGE_WORKER_LOG";

/// The variable to pass to a worker (bwrap `--setenv` after `--clearenv`): the parent's effective
/// directives, or `warn` before `init`.
pub fn worker_env() -> (&'static str, String) {
    (WORKER_ENV, init::directives().unwrap_or("warn").to_owned())
}

/// A worker's `main`: installs a stderr-only subscriber before `run` confines the process, then
/// logs a failure as an error the parent relays. Never probes its descriptors or opens files.
pub fn run_worker<E: Into<anyhow::Error>>(
    kind: &'static str,
    run: impl FnOnce() -> Result<(), E>,
) -> ExitCode {
    let filter = filter::worker_filter(std::env::var(WORKER_ENV).ok().as_deref());
    stderr::set_mode(stderr::Mode::Worker);
    let _ = tracing_subscriber::registry()
        .with(vec![init::stderr_layer(stderr::Mode::Worker)])
        .with(filter)
        .with(filter::secret_cap())
        .try_init();
    init::install_panic_hook(false);
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let error = error.into();
            tracing::error!(worker = kind, error = %format_args!("{error:#}"), "worker failed");
            ExitCode::FAILURE
        }
    }
}
