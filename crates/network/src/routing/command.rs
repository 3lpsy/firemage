use super::coordination::NamespaceLock;
use anyhow::{Context, ensure};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const MAX_OUTPUT: u64 = 16 * 1024 * 1024;

pub(crate) struct Mutation {
    authority: Authority,
    deadline: Instant,
    rollback: bool,
}
enum Authority {
    Locked(NamespaceLock),
    #[cfg(test)]
    CommandFixture(Option<std::path::PathBuf>),
    #[cfg(test)]
    SpawnFixture(std::sync::Arc<std::sync::atomic::AtomicU32>),
}
impl Mutation {
    pub async fn acquire() -> anyhow::Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(60);
        Ok(Self {
            authority: Authority::Locked(NamespaceLock::acquire().await?),
            deadline,
            rollback: false,
        })
    }
    pub fn begin_rollback(&mut self) {
        self.rollback = true;
    }
    pub fn ensure_current(&self) -> anyhow::Result<()> {
        match &self.authority {
            Authority::Locked(lock) => lock.ensure_current(),
            #[cfg(test)]
            Authority::CommandFixture(_) | Authority::SpawnFixture(_) => Ok(()),
        }
    }
    pub async fn output(
        &self,
        tool: &str,
        args: &[&str],
        input: Option<&str>,
    ) -> anyhow::Result<Vec<u8>> {
        self.ensure_current()?;
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        let reserve = if self.rollback {
            Duration::ZERO
        } else {
            Duration::from_secs(10)
        };
        let wait = remaining
            .saturating_sub(reserve)
            .min(Duration::from_secs(10));
        ensure!(
            !wait.is_zero(),
            "managed network mutation deadline exhausted"
        );
        let program = std::path::PathBuf::from(tool);
        #[cfg(test)]
        let program = if let Authority::CommandFixture(Some(directory)) = &self.authority
            && matches!(tool, "ip" | "nft")
        {
            directory.join(tool)
        } else {
            program
        };
        let mut child = Command::new(&program)
            .args(args)
            .kill_on_drop(true)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("cannot start {tool}"))?;
        #[cfg(test)]
        if let Authority::SpawnFixture(pid) = &self.authority {
            pid.store(
                child.id().expect("spawned child PID"),
                std::sync::atomic::Ordering::SeqCst,
            );
        }
        let stdout = child.stdout.take().context("network command stdout")?;
        let stderr = child.stderr.take().context("network command stderr")?;
        let read = |stream: Box<dyn tokio::io::AsyncRead + Send + Unpin>| {
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                stream.take(MAX_OUTPUT + 1).read_to_end(&mut bytes).await?;
                anyhow::ensure!(
                    bytes.len() as u64 <= MAX_OUTPUT,
                    "network command output exceeds limit"
                );
                anyhow::Ok(bytes)
            })
        };
        let mut output = read(Box::new(stdout));
        let mut errors = read(Box::new(stderr));
        let operation = async {
            if let Some(input) = input {
                let mut stdin = child.stdin.take().context("network command stdin")?;
                stdin.write_all(input.as_bytes()).await?;
                stdin.shutdown().await?;
            }
            let status = child.wait().await?;
            anyhow::Ok((status, (&mut output).await??, (&mut errors).await??))
        };
        let result = match tokio::time::timeout(wait, operation).await {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!(
                "{tool} {args:?} timed out; command terminated and reaped"
            )),
        };
        let (status, output, errors) = match result {
            Ok(result) => result,
            Err(error) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                output.abort();
                errors.abort();
                return Err(error);
            }
        };
        ensure!(
            status.success(),
            "{tool} {args:?} failed: {}",
            String::from_utf8_lossy(&errors)
        );
        Ok(output)
    }
    pub async fn ip(&self, args: &[&str]) -> anyhow::Result<()> {
        self.output("ip", args, None).await.map(|_| ())
    }
    pub async fn nft(&self, script: &str) -> anyhow::Result<()> {
        self.output("nft", &["-f", "-"], Some(script))
            .await
            .map(|_| ())
    }
    pub async fn json(&self, tool: &str, args: &[&str]) -> anyhow::Result<serde_json::Value> {
        serde_json::from_slice(&self.output(tool, args, None).await?)
            .context("invalid network inspection JSON")
    }
    #[cfg(test)]
    pub(crate) fn fixture_with_tools(directory: &std::path::Path) -> Self {
        Self {
            authority: Authority::CommandFixture(Some(directory.into())),
            deadline: Instant::now() + Duration::from_secs(60),
            rollback: false,
        }
    }
}

#[cfg(test)]
#[path = "tests/command_tests.rs"]
mod tests;
