use anyhow::Context;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWrite},
    process::Command,
};

/// Wall-clock budget for one isolated debugfs invocation.
pub(crate) const READ_BUDGET: Duration = Duration::from_secs(60);

/// Runs one debugfs invocation, streaming stdout into `output` up to `max_bytes`. The
/// parser's diagnostics travel with every failure, a timeout included.
pub(crate) async fn run(
    command: &mut Command,
    output: &mut (impl AsyncWrite + Unpin),
    max_bytes: u64,
    budget: Duration,
) -> anyhow::Result<u64> {
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("starting the guest filesystem reader; install e2fsprogs")?;
    let mut stdout = child
        .stdout
        .take()
        .context("missing reader stdout")?
        .take(max_bytes.checked_add(1).context("invalid file limit")?);
    let mut stderr = child
        .stderr
        .take()
        .context("missing reader stderr")?
        .take(8193);
    let mut diagnostic = Vec::new();
    let result = tokio::time::timeout(budget, async {
        let (count, _) = tokio::try_join!(
            async {
                let count = tokio::io::copy(&mut stdout, output).await?;
                anyhow::ensure!(
                    count <= max_bytes,
                    "guest filesystem output exceeds configured limit"
                );
                anyhow::Ok(count)
            },
            async {
                stderr.read_to_end(&mut diagnostic).await?;
                anyhow::ensure!(
                    diagnostic.len() <= 8192,
                    "guest filesystem diagnostics exceeded limit"
                );
                anyhow::Ok(())
            },
        )?;
        let status = child.wait().await?;
        let detail = scrub(&diagnostic);
        anyhow::ensure!(status.success(), "guest filesystem reader {status}{detail}");
        if !detail.is_empty() {
            return Err(firemage_errors::upstream!(
                "guest filesystem read failed{detail}"
            ));
        }
        anyhow::Ok(count)
    })
    .await;
    match result {
        Ok(Ok(count)) => Ok(count),
        result => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            match result {
                Ok(Err(error)) => Err(error),
                Err(_) => anyhow::bail!(
                    "guest filesystem read timed out after {} seconds{}",
                    budget.as_secs(),
                    scrub(&diagnostic)
                ),
                Ok(Ok(_)) => unreachable!(),
            }
        }
    }
}

/// Puts the reader's diagnostic into `what`'s message, which is all a request log or an API
/// error shows; the cause chain and its status kind stay attached.
pub(crate) fn failed(error: anyhow::Error, what: &str) -> anyhow::Error {
    let message = format!("{what}: {error:#}");
    error.context(message)
}

/// The parser's stderr without its version banner, one line, control characters escaped and
/// at most 512 characters; empty when debugfs reported nothing.
fn scrub(diagnostic: &[u8]) -> String {
    let text = String::from_utf8_lossy(diagnostic);
    let lines: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("debugfs "))
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let joined = lines.join("; ");
    let escaped: String = joined
        .chars()
        .flat_map(|c| {
            let escaped = c.is_control().then(|| c.escape_default());
            escaped
                .into_iter()
                .flatten()
                .chain((!c.is_control()).then_some(c))
        })
        .take(512)
        .collect();
    format!(": {escaped}")
}
