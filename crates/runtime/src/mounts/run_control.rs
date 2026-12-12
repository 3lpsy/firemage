use super::StartMode;
use crate::{
    Runtime,
    guest_control::{InvalidControlReply, MountRunIdentity},
};
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_guest_control_protocol::{Command, MOUNT_CONTROL_VERSION, Request, Response};
use firemage_mount_types::MountRunPhase;
use firemage_orm::vms;
use firemage_wire::VmSpec;
use std::time::Duration;

impl Runtime {
    pub(super) async fn mounts_prepare_run(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        mode: StartMode,
    ) -> anyhow::Result<Option<MountRunIdentity>> {
        tokio::time::timeout(
            Duration::from_secs(90),
            self.mounts_prepare_run_inner(row, spec, mode),
        )
        .await
        .expected(
            firemage_errors::Kind::Upstream,
            "guest mount control admission timed out",
        )?
    }

    async fn mounts_prepare_run_inner(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        mode: StartMode,
    ) -> anyhow::Result<Option<MountRunIdentity>> {
        if !self.is_managed_control_boot(row) {
            firemage_errors::ensure_state!(
                spec.mounts.is_empty(),
                "compatible managed mount control is required"
            );
            return Ok(None);
        }
        let saved = self.guest_mount_run_identity(row)?;
        if mode != StartMode::Initial && saved.is_none() {
            firemage_errors::ensure_state!(
                spec.mounts.is_empty(),
                "legacy mounted guests require a fresh compatible boot"
            );
            return Ok(None);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
        let status = loop {
            ensure_admission_alive(row)?;
            let capabilities = tokio::time::timeout(
                Duration::from_secs(2),
                self.mount_run_exchange(row, spec, 0, Command::MountCapabilities),
            )
            .await
            .map_err(anyhow::Error::from)
            .and_then(|result| result);
            let attempt = match capabilities {
                Ok(_) => self.guest_control_status(row, spec).await,
                Err(error) => Err(error),
            };
            match attempt {
                Ok(status) => {
                    ensure_admission_alive(row)?;
                    break status;
                }
                Err(error) => {
                    if !is_startup_transport_error(&error) {
                        return Err(error);
                    }
                    ensure_admission_alive(row)?;
                    if tokio::time::Instant::now() >= deadline {
                        return Err(firemage_errors::upstream!(
                            "guest mount control admission timed out: {error:#}"
                        ));
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        };
        let run = if mode == StartMode::Initial {
            self.prepare_guest_mount_run(row, &status)?
        } else {
            self.record_guest_control_status(row, &status)?;
            self.guest_mount_run_identity(row)?
                .context("saved mount run process changed")?
        };
        ensure_admission_alive(row)?;
        self.mount_run_exchange(
            row,
            spec,
            status.generation,
            Command::AdoptRun {
                run_token: run.run_token.clone(),
                bindings: run.boot_bindings.clone(),
            },
        )
        .await?;
        Ok(Some(run))
    }

    pub(super) async fn mount_run_exchange(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        generation: u64,
        command: Command,
    ) -> anyhow::Result<Response> {
        let expected_run = match &command {
            Command::AdoptRun { run_token, .. }
            | Command::ReleaseBoot { run_token, .. }
            | Command::SuspendRun { run_token, .. }
            | Command::ResumeRun { run_token, .. }
            | Command::AbortSuspension { run_token, .. }
            | Command::MountFailure { run_token, .. } => Some(run_token.clone()),
            _ => None,
        };
        let requires_read_only = matches!(command, Command::MountCapabilities)
            && spec.mounts.iter().any(|mount| mount.is_guest_read_only());
        let response = self
            .guest_control_response(
                row,
                spec,
                &Request {
                    version: MOUNT_CONTROL_VERSION,
                    request_id: uuid::Uuid::new_v4().to_string(),
                    expected_generation: generation,
                    generation,
                    command,
                },
            )
            .await?;
        if requires_read_only {
            anyhow::ensure!(
                response
                    .mount_capabilities
                    .as_ref()
                    .is_some_and(|capabilities| capabilities.read_only_views),
                "read-only guest mounts require an updated guest helper and a fresh boot"
            );
        }
        if let Some(run) = expected_run {
            anyhow::ensure!(
                response
                    .mount_progress
                    .as_ref()
                    .and_then(|progress| progress.run_token.as_ref())
                    == Some(&run),
                "guest mount reply belongs to another run"
            );
        }
        Ok(response)
    }

    pub(super) async fn mounts_release_boot(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        run: &MountRunIdentity,
    ) -> anyhow::Result<()> {
        let status = self.guest_control_status(row, spec).await?;
        let reply = self
            .mount_run_exchange(
                row,
                spec,
                status.generation,
                Command::ReleaseBoot {
                    run_token: run.run_token.clone(),
                    bindings: run.boot_bindings.clone(),
                },
            )
            .await?;
        anyhow::ensure!(
            reply
                .mount_progress
                .as_ref()
                .is_some_and(|view| view.phase == MountRunPhase::Active),
            "guest boot release remains suspended"
        );
        self.record_guest_mount_phase(row, MountRunPhase::Active, None)
    }
}

fn ensure_admission_alive(row: &vms::Model) -> anyhow::Result<()> {
    anyhow::ensure!(
        row.pid
            .zip(row.process_start.as_deref())
            .is_some_and(|(pid, start)| firemage_runtime_process::is_alive(pid, start)),
        "guest process exited before mount control became ready"
    );
    Ok(())
}

// Complete protocol rejections stay terminal even when their cause contains an I/O error.
fn is_startup_transport_error(error: &anyhow::Error) -> bool {
    if error.is::<InvalidControlReply>() {
        return false;
    }
    if error.is::<tokio::time::error::Elapsed>() {
        return true;
    }
    error.downcast_ref::<std::io::Error>().is_some_and(|error| {
        matches!(
            error.kind(),
            std::io::ErrorKind::NotFound
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::Interrupted
                | std::io::ErrorKind::WouldBlock
        )
    })
}

#[cfg(test)]
mod tests;
