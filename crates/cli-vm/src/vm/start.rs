use firemage_cli_support::backend::Backend;
use firemage_cli_support::tail::LogTail;
use firemage_cli_support::{direct, print, tail};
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
                print(&super::spec::wait_started(client, &started, timeout, exit_code).await?)
            } else {
                print(&started)
            }
        }
        Backend::Direct(_) => {
            let outcome =
                direct::run_vm(backend, id, overrides, &flags.outputs(), flags.quiet).await?;
            outcome.exit()
        }
    }
}

/// What `vm logs` reads: one page, one rotated segment, the whole history, or a live tail.
pub struct LogRead {
    pub run: Option<String>,
    pub stream: Option<LogStream>,
    pub follow: bool,
    pub segment: Option<u64>,
    pub full: bool,
}

/// Prints one log page, every segment then the live file (`--full`), or follows until Ctrl-C.
pub async fn logs(backend: &Backend, id: &str, read: LogRead) -> anyhow::Result<()> {
    let run = read.run.as_deref();
    if read.full {
        let first = backend.read_log(id, run, read.stream, None, None).await?;
        for n in first.first_segment.max(1)..=first.segments {
            dump(backend, id, run, first.stream, Some(n)).await?;
        }
        return dump(backend, id, run, first.stream, None).await;
    }
    if !read.follow {
        let page = backend
            .read_log(id, run, read.stream, None, read.segment)
            .await?;
        return print(&page);
    }
    let mut tail = LogTail::new(read.stream, run);
    let mut signal = Box::pin(firemage_engine::shutdown_signal());
    loop {
        tail.pump(backend, id).await?;
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {}
            _ = &mut signal => return Ok(()),
        }
    }
}

/// Writes one whole file (a segment, or the live log until it ends or rotates) to stdout.
async fn dump(
    backend: &Backend,
    id: &str,
    run: Option<&str>,
    stream: LogStream,
    segment: Option<u64>,
) -> anyhow::Result<()> {
    let mut offset = 0;
    loop {
        let page = backend
            .read_log(id, run, Some(stream), Some(offset), segment)
            .await?;
        let bytes = tail::bytes(&page);
        if page.reset || bytes.is_empty() {
            return Ok(());
        }
        tail::write(&bytes)?;
        offset = page.offset;
    }
}
