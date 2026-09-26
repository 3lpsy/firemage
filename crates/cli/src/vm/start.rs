use crate::backend::Backend;
use firemage_manifest::Output;
use firemage_wire::{LogStream, RunOverrides, VmAction};

/// Direct-only start options: declared outputs and serial echo.
#[derive(clap::Args, Clone, Default)]
pub struct StartFlags {
    /// Guest file copied to outputs/ after the VM stops; missing files fail the run.
    #[arg(long = "output")]
    pub output: Vec<String>,
    /// Like --output, but a missing file is not an error.
    #[arg(long = "optional-output")]
    pub optional_output: Vec<String>,
    /// Do not echo the guest serial console to stdout.
    #[arg(long)]
    pub quiet: bool,
}
impl StartFlags {
    pub fn is_empty(&self) -> bool {
        self.output.is_empty() && self.optional_output.is_empty() && !self.quiet
    }
    pub fn outputs(&self) -> Vec<Output> {
        self.output
            .iter()
            .map(|path| Output {
                path: path.clone(),
                optional: false,
            })
            .chain(self.optional_output.iter().map(|path| Output {
                path: path.clone(),
                optional: true,
            }))
            .collect()
    }
}

/// Remote: post the action (then optionally wait). Direct: the foreground run, which ends
/// the process with the guest exit code.
pub async fn start(
    backend: &Backend,
    id: &str,
    overrides: Option<RunOverrides>,
    flags: &StartFlags,
    wait: bool,
    timeout: u64,
    exit_code: bool,
) -> anyhow::Result<()> {
    match backend {
        Backend::Remote(client) => {
            anyhow::ensure!(
                flags.is_empty(),
                "--output and --quiet apply to direct mode only"
            );
            let started = backend.action(id, VmAction::Start { overrides }).await?;
            if wait {
                crate::print(&super::spec::wait(client, id, timeout, exit_code).await?)
            } else {
                crate::print(&started)
            }
        }
        Backend::Direct(_) => {
            let outcome =
                crate::direct::run_vm(backend, id, overrides, &flags.outputs(), flags.quiet)
                    .await?;
            outcome.exit()
        }
    }
}

/// Prints one log page, or follows the stream until Ctrl-C.
pub async fn logs(
    backend: &Backend,
    id: &str,
    run: Option<&str>,
    stream: Option<LogStream>,
    follow: bool,
) -> anyhow::Result<()> {
    if !follow {
        return crate::print(&backend.read_log(id, run, stream, None).await?);
    }
    use std::io::Write;
    let mut offset = Some(0);
    let mut signal = Box::pin(firemage_engine::shutdown_signal());
    loop {
        let page = backend.read_log(id, run, stream, offset).await?;
        if page.reset {
            offset = Some(0);
            continue;
        }
        if !page.text.is_empty() {
            let mut out = std::io::stdout().lock();
            out.write_all(page.text.as_bytes())?;
            out.flush()?;
        }
        offset = Some(page.offset);
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {}
            _ = &mut signal => return Ok(()),
        }
    }
}
