use super::{RunControl, controller::current};
use firemage_guest_control_protocol::MountRunBinding;
use firemage_mount_types::{MountHealth, MountRunPhase};
use std::io;

impl RunControl {
    pub(crate) fn is_abort_required(
        &self,
        token: &str,
        owner: &str,
        bindings: &[MountRunBinding],
    ) -> io::Result<bool> {
        firemage_guest_control_protocol::ensure_mount_run_bindings(bindings)?;
        let state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let record = current(&state, token)?;
        let current = record
            .progress
            .mounts
            .iter()
            .map(|mount| {
                Ok(MountRunBinding {
                    mount_id: mount.mount_id.clone(),
                    guest_path: mount.guest_path.clone(),
                    generation: mount
                        .binding_generation
                        .ok_or_else(|| io::Error::other("missing mount binding generation"))?,
                    startup: mount.startup,
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        if bindings != current {
            return Err(io::Error::other(
                "mount suspension cleanup binding set changed",
            ));
        }
        if !record.released {
            return Err(io::Error::other(
                "initial boot cannot abort its readiness barrier",
            ));
        }
        if record.freeze_owner.is_none() && record.last_thaw.as_deref() == Some(owner) {
            return Ok(false);
        }
        if record.freeze_owner.as_deref() != Some(owner) {
            return Err(io::Error::other(
                "mount suspension cleanup requires its owner",
            ));
        }
        Ok(true)
    }

    // The host has fenced writers; abort preserves history without minting settlement or readiness.
    pub(crate) fn abort(&self, token: &str, owner: &str) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let mut record = current(&state, token)?.clone();
        if record.freeze_owner.as_deref() != Some(owner) || !record.released {
            return Err(io::Error::other("mount suspension cleanup owner changed"));
        }
        record.freeze_owner = None;
        record.last_thaw = Some(owner.into());
        record.progress.phase = MountRunPhase::Active;
        record.resume_ready.clear();
        for mount in &mut record.progress.mounts {
            if mount.health != MountHealth::Failed {
                mount.health = MountHealth::Disconnected;
                mount.error = None;
            }
        }
        self.commit(&mut state, record)?;
        state.admissions.clear();
        Ok(())
    }
}
