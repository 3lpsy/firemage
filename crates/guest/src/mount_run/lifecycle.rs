use super::{RunControl, controller::current};
use firemage_guest_control_protocol::MountRunBinding;
use firemage_mount_types::{MountHealth, MountInitialState, MountRunPhase, MountStartup};
use std::io;

impl RunControl {
    pub(crate) fn release(&self, token: &str, boot: &[MountRunBinding]) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let mut record = current(&state, token)?.clone();
        if record.boot_bindings != boot {
            return Err(io::Error::other("mount boot release set changed"));
        }
        // Durable run identity owns replay, even after control-cache eviction or a later freeze.
        if record.released {
            return Ok(());
        }
        if record.freeze_owner.is_some() || record.progress.phase != MountRunPhase::Preparing {
            return Err(io::Error::other("mount boot release is suspended"));
        }
        for required in boot
            .iter()
            .filter(|binding| binding.startup == MountStartup::Blocking)
        {
            if !record.progress.mounts.iter().any(|mount| {
                mount.mount_id == required.mount_id
                    && mount.binding_generation == Some(required.generation)
                    && mount.initial == MountInitialState::Complete
                    && mount.health != MountHealth::Failed
            }) {
                return Err(io::Error::other(
                    "blocking mount initial synchronization is incomplete",
                ));
            }
        }
        record.released = true;
        record.progress.phase = MountRunPhase::Active;
        self.storage.save(&record)?;
        self.storage.ready(&record)?;
        self.progress.publish(record.progress.clone())?;
        state.record = Some(record);
        Ok(())
    }

    pub(crate) fn suspend(&self, token: &str, owner: &str) -> io::Result<()> {
        firemage_guest_control_protocol::ensure_mount_run_token(owner)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let mut record = current(&state, token)?.clone();
        if let Some(existing) = &record.freeze_owner {
            return if existing == owner {
                Ok(())
            } else {
                Err(io::Error::other("mount freezer already has another owner"))
            };
        }
        record.freeze_owner = Some(owner.into());
        record.progress.phase = MountRunPhase::Suspended;
        record.resume_ready.clear();
        self.commit(&mut state, record)?;
        state.admissions.clear();
        Ok(())
    }

    // The caller thaws only when this returns true, then durably commits that owner's completion.
    pub(crate) fn is_resume_required(&self, token: &str, owner: &str) -> io::Result<bool> {
        let state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let record = current(&state, token)?;
        if record.freeze_owner.is_none() && record.last_thaw.as_deref() == Some(owner) {
            return Ok(false);
        }
        if record.freeze_owner.as_deref() != Some(owner) {
            return Err(io::Error::other("mount thaw requires its freezer owner"));
        }
        if record.progress.mounts.iter().any(|mount| {
            record.resume_ready.get(&mount.mount_id) != mount.binding_generation.as_ref()
                || mount.health == MountHealth::Failed
        }) {
            return Err(io::Error::other(
                "all frozen mounts must reconcile before resume",
            ));
        }
        Ok(true)
    }

    pub(crate) fn resume(&self, token: &str, owner: &str) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let mut record = current(&state, token)?.clone();
        if record.freeze_owner.as_deref() != Some(owner) {
            return Err(io::Error::other("mount thaw owner changed"));
        }
        record.freeze_owner = None;
        record.last_thaw = Some(owner.into());
        record.released = true;
        record.progress.phase = MountRunPhase::Active;
        self.storage.save(&record)?;
        self.storage.ready(&record)?;
        self.progress.publish(record.progress.clone())?;
        state.record = Some(record);
        Ok(())
    }
}
