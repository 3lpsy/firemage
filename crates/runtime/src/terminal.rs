use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_wire::{TerminalInput, TerminalState, TerminalStatus, VmSpec};
use std::os::fd::AsFd;
use tokio::io::AsyncWriteExt;

impl Runtime {
    pub async fn terminal_status(&self, owner: &str, id: &str) -> anyhow::Result<TerminalStatus> {
        let _guard = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let state = if !spec.terminal {
            TerminalState::Disabled
        } else if row.state != "running" {
            TerminalState::NotRunning
        } else {
            let mut children = self.children.lock().await;
            if let Some(child) = children.get_mut(id) {
                if child.try_wait()?.is_some() {
                    TerminalState::NotRunning
                } else if child.stdin.is_some() {
                    TerminalState::Available
                } else {
                    TerminalState::RestartRequired
                }
            } else {
                TerminalState::RestartRequired
            }
        };
        Ok(TerminalStatus { state })
    }

    // Only the assigned child's stdin is writable; input never names a host path or command.
    pub async fn terminal_input(
        &self,
        owner: &str,
        id: &str,
        input: &TerminalInput,
    ) -> anyhow::Result<()> {
        input.validate()?;
        let _guard = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_state!(
            spec.terminal && spec.socket.is_none(),
            "terminal is disabled"
        );
        firemage_errors::ensure_state!(row.state == "running", "terminal requires a running VM");
        // Keep the original pipe on the child if this request is cancelled or times out.
        let stdin = {
            let mut children = self.children.lock().await;
            let child = children.get_mut(id).expected(
                firemage_errors::Kind::Conflict,
                "terminal unavailable after server restart; stop and start the VM",
            )?;
            firemage_errors::ensure_state!(child.try_wait()?.is_none(), "VM process has stopped");
            child
                .stdin
                .as_ref()
                .context("VM has no terminal input")?
                .as_fd()
                .try_clone_to_owned()?
        };
        let mut stdin =
            tokio::process::ChildStdin::from_std(std::process::ChildStdin::from(stdin))?;
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            stdin.write_all(input.input.as_bytes()),
        )
        .await
        .expected(
            firemage_errors::Kind::Upstream,
            "terminal input timed out; some input may have been delivered",
        )??;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
