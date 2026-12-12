use super::{RunControl, controller::current};
use firemage_mount_types::*;
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};

impl RunControl {
    pub(crate) fn begin(
        &self,
        id: &str,
        epoch: u64,
        operation: SyncOperation,
        flush: Option<String>,
    ) -> io::Result<SyncTicket> {
        operation.ensure_valid().map_err(io::Error::other)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let mut record = current(&state, &operation.run_token)?.clone();
        let mount = record
            .progress
            .mounts
            .iter_mut()
            .find(|mount| {
                mount.mount_id == id
                    && mount.binding_generation == Some(operation.binding_generation)
            })
            .ok_or_else(|| io::Error::other("mount operation binding was replaced"))?;
        if mount.health == MountHealth::Failed {
            return Err(io::Error::other("mount operation binding is fenced"));
        }
        if let Some((previous, previous_epoch)) = state.admissions.get(id)
            && previous.operation == operation
            && *previous_epoch == epoch
        {
            return Ok(previous.clone());
        }
        let ticket = SyncTicket {
            operation,
            captured_flush_token: flush,
        };
        ticket.ensure_valid().map_err(io::Error::other)?;
        mount.health = MountHealth::Syncing;
        mount.error = None;
        self.commit(&mut state, record)?;
        state.admissions.insert(id.into(), (ticket.clone(), epoch));
        Ok(ticket)
    }

    pub(crate) fn committed(
        &self,
        id: &str,
        epoch: u64,
        ticket: &SyncTicket,
        revision: u64,
    ) -> io::Result<()> {
        ticket.ensure_valid().map_err(io::Error::other)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        current(&state, &ticket.operation.run_token)?;
        if state.admissions.get(id) != Some(&(ticket.clone(), epoch)) {
            return Err(firemage_mount_sync::changed(
                "mount completion operation was replaced",
            ));
        }
        let mut record = current(&state, &ticket.operation.run_token)?.clone();
        let mount = record
            .progress
            .mounts
            .iter_mut()
            .find(|mount| {
                mount.mount_id == id
                    && mount.binding_generation == Some(ticket.operation.binding_generation)
            })
            .ok_or_else(|| io::Error::other("mount completion binding was replaced"))?;
        if mount.health == MountHealth::Failed {
            return Err(io::Error::other("mount completion binding is fenced"));
        }
        if mount
            .completed_revision
            .is_some_and(|previous| revision < previous)
        {
            return Err(io::Error::other("mount completion revision went backwards"));
        }
        if mount.initial == MountInitialState::Complete
            && mount.completed_revision == Some(revision)
            && mount.health == MountHealth::Healthy
        {
            return Ok(());
        }
        mount.initial = MountInitialState::Complete;
        mount.health = MountHealth::Healthy;
        mount.completed_revision = Some(revision);
        mount.completed_at_ms = Some(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_millis()
                .try_into()
                .map_err(io::Error::other)?,
        );
        mount.error = None;
        if record.freeze_owner.is_some() {
            record
                .resume_ready
                .insert(id.into(), ticket.operation.binding_generation);
        }
        self.commit(&mut state, record)
    }

    pub(crate) fn failure(
        &self,
        token: &str,
        id: &str,
        generation: u64,
        code: MountErrorCode,
    ) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let mut record = current(&state, token)?.clone();
        let mount = record
            .progress
            .mounts
            .iter_mut()
            .find(|mount| mount.mount_id == id && mount.binding_generation == Some(generation))
            .ok_or_else(|| io::Error::other("mount failure binding was replaced"))?;
        mount.health = match code {
            MountErrorCode::SourceUnavailable | MountErrorCode::SyncRetrying => {
                MountHealth::Retrying
            }
            _ => MountHealth::Failed,
        };
        mount.error = Some(MountProgressError::new(code));
        self.commit(&mut state, record)
    }

    pub(crate) fn disconnected(&self, id: &str, epoch: u64) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        if !state
            .admissions
            .get(id)
            .is_some_and(|(_, admitted_epoch)| *admitted_epoch == epoch)
        {
            return Ok(());
        }
        let Some(mut record) = state.record.clone() else {
            return Ok(());
        };
        if let Some(mount) = record
            .progress
            .mounts
            .iter_mut()
            .find(|mount| mount.mount_id == id)
            && mount.health != MountHealth::Failed
        {
            mount.health = MountHealth::Disconnected;
            mount.error = None;
        }
        self.commit(&mut state, record)
    }
}
