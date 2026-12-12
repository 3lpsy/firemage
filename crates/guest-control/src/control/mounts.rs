use super::state::Control;
use firemage_guest_control_protocol::Command;
use std::io;

impl Control {
    pub(super) fn apply_mount_command(&mut self, command: &Command) -> io::Result<Option<()>> {
        let Some(run) = self.mounts.run.get() else {
            return if command.is_mount_v2() {
                Err(io::Error::other("mount run service is unavailable"))
            } else {
                Ok(None)
            };
        };
        if matches!(
            command,
            Command::AdoptRun { .. }
                | Command::ReleaseBoot { .. }
                | Command::ResumeRun { .. }
                | Command::AbortSuspension { .. }
        ) {
            self.mounts.ensure_read_only_current()?;
        }
        match command {
            Command::AdoptRun {
                run_token,
                bindings,
            } => {
                run.adopt(run_token, bindings, &self.mounts.definitions())?;
                self.mounts.adopt_flush(run_token);
            }
            Command::ReleaseBoot {
                run_token,
                bindings,
            } => run.release(run_token, bindings)?,
            Command::SuspendRun {
                run_token,
                freeze_id,
            } => {
                run.suspend(run_token, freeze_id)?;
                crate::mounts::freeze(true)?;
            }
            Command::ResumeRun {
                run_token,
                freeze_id,
            } => {
                if run.is_resume_required(run_token, freeze_id)? {
                    crate::mounts::freeze(false)?;
                    if let Err(error) = run.resume(run_token, freeze_id) {
                        crate::mounts::freeze(true)?;
                        return Err(error);
                    }
                }
            }
            Command::AbortSuspension {
                run_token,
                freeze_id,
                bindings,
            } => {
                if run.is_abort_required(run_token, freeze_id, bindings)? {
                    crate::mounts::freeze(false)?;
                    if let Err(error) = run.abort(run_token, freeze_id) {
                        crate::mounts::freeze(true)?;
                        return Err(error);
                    }
                }
            }
            Command::MountFailure {
                run_token,
                mount_id,
                binding_generation,
                code,
            } => run.failure(run_token, mount_id, *binding_generation, *code)?,
            _ => return Ok(None),
        }
        Ok(Some(()))
    }
}
