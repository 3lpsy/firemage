use super::{record::Record, storage::Storage};
use crate::mount_progress::ProgressView;
use firemage_guest_control_protocol::{Binding, MountRunBinding};
use firemage_mount_types::*;
use std::{
    collections::BTreeMap,
    fs::File,
    io,
    sync::{Arc, Mutex},
};

pub(crate) struct RunControl {
    pub(super) state: Mutex<State>,
    pub(super) storage: Storage,
    pub(super) progress: Arc<ProgressView>,
    pub(super) kernel_boot: String,
}

pub(super) struct State {
    pub(super) record: Option<Record>,
    pub(super) admissions: BTreeMap<String, (SyncTicket, u64)>,
}

impl RunControl {
    pub(crate) fn open(
        directory: File,
        kernel_boot: String,
        progress: Arc<ProgressView>,
    ) -> io::Result<Arc<Self>> {
        firemage_guest_control_protocol::ensure_mount_run_token(&kernel_boot)?;
        Self::open_using(Storage::new(directory), kernel_boot, progress)
    }

    pub(super) fn open_using(
        storage: Storage,
        kernel_boot: String,
        progress: Arc<ProgressView>,
    ) -> io::Result<Arc<Self>> {
        firemage_guest_control_protocol::ensure_mount_run_token(&kernel_boot)?;
        let record = storage
            .load()?
            .filter(|record| record.kernel_boot == kernel_boot);
        if record.is_none() {
            super::flush::discard(&storage)?;
        }
        Ok(Arc::new(Self {
            state: Mutex::new(State {
                record,
                admissions: BTreeMap::new(),
            }),
            storage,
            progress,
            kernel_boot,
        }))
    }

    pub(super) fn commit(&self, state: &mut State, record: Record) -> io::Result<()> {
        if let Err(error) = self.storage.save(&record) {
            let _ = self.progress.publish(VmMountStatus::default());
            return Err(error);
        }
        self.progress.publish(record.progress.clone())?;
        state.record = Some(record);
        Ok(())
    }

    pub(crate) fn adopt(
        &self,
        token: &str,
        boot: &[MountRunBinding],
        bindings: &[Binding],
    ) -> io::Result<()> {
        firemage_guest_control_protocol::ensure_mount_run_token(token)?;
        firemage_guest_control_protocol::ensure_mount_run_bindings(boot)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        if let Some(record) = &state.record {
            if record.progress.run_token.as_deref() == Some(token) {
                if record.boot_bindings != boot {
                    return Err(io::Error::other(
                        "mount run token was reused for another boot set",
                    ));
                }
                if record.progress.mounts.len() != bindings.len()
                    || bindings.iter().any(|binding| {
                        !record.progress.mounts.iter().any(|mount| {
                            mount.mount_id == binding.config.attachment.mount_id
                                && mount.guest_path == binding.config.attachment.guest_path
                                && mount.binding_generation == Some(binding.generation)
                        })
                    })
                {
                    return Err(io::Error::other(
                        "adopted mount run differs from prepared bindings",
                    ));
                }
                if record.released && record.progress.phase == MountRunPhase::Active {
                    self.storage.ready(record)?;
                }
                return self.progress.publish(record.progress.clone());
            }
            if record.progress.phase != MountRunPhase::Suspended {
                return Err(io::Error::other(
                    "mount run replacement requires owned suspension",
                ));
            }
        }
        let current = bindings
            .iter()
            .map(MountRunBinding::from)
            .collect::<Vec<_>>();
        if current != boot {
            return Err(io::Error::other(
                "mount run boot set differs from prepared bindings",
            ));
        }
        let owner = state
            .record
            .as_ref()
            .and_then(|record| record.freeze_owner.clone());
        let phase = if owner.is_some() {
            MountRunPhase::Suspended
        } else {
            MountRunPhase::Preparing
        };
        let record = Record {
            version: 2,
            kernel_boot: self.kernel_boot.clone(),
            boot_bindings: boot.to_vec(),
            progress: VmMountStatus {
                availability: MountStatusAvailability::Current,
                phase,
                run_token: Some(token.into()),
                mounts: bindings
                    .iter()
                    .map(|binding| status(binding, token, Some(binding.config.attachment.startup)))
                    .collect(),
            },
            released: false,
            freeze_owner: owner,
            last_thaw: None,
            resume_ready: BTreeMap::new(),
            outbound: outbound(bindings.iter()),
        };
        self.commit(&mut state, record)?;
        state.admissions.clear();
        Ok(())
    }

    pub(crate) fn replace_bindings(&self, bindings: &[(Binding, bool)]) -> io::Result<()> {
        self.update_bindings(bindings, true)
    }
    pub(crate) fn renew_binding(&self, bindings: &[(Binding, bool)]) -> io::Result<()> {
        self.update_bindings(bindings, false)
    }
    fn update_bindings(&self, bindings: &[(Binding, bool)], repair_failed: bool) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let Some(mut record) = state.record.clone() else {
            return Ok(());
        };
        let token = record.run_token()?.to_owned();
        let rows = bindings
            .iter()
            .map(|(binding, active)| {
                let mut row = record
                    .progress
                    .mounts
                    .iter()
                    .find(|mount| {
                        mount.mount_id == binding.config.attachment.mount_id
                            && mount.guest_path == binding.config.attachment.guest_path
                            && mount.binding_generation == Some(binding.generation)
                    })
                    .cloned()
                    .unwrap_or_else(|| status(binding, &token, None));
                if !active {
                    row.health = MountHealth::Failed;
                    row.error = Some(MountProgressError::new(MountErrorCode::BindingUnavailable));
                } else if repair_failed
                    && row.health == MountHealth::Failed
                    && row
                        .error
                        .as_ref()
                        .is_some_and(|error| error.code == MountErrorCode::BindingUnavailable)
                {
                    row.health = if row.initial == MountInitialState::Complete {
                        MountHealth::Disconnected
                    } else {
                        MountHealth::Pending
                    };
                    row.error = None;
                }
                row
            })
            .collect();
        record.progress.mounts = rows;
        record.outbound = outbound(bindings.iter().map(|(binding, _)| binding));
        record.resume_ready.retain(|id, generation| {
            record
                .progress
                .mounts
                .iter()
                .any(|mount| &mount.mount_id == id && mount.binding_generation == Some(*generation))
        });
        self.commit(&mut state, record)?;
        state.admissions.retain(|id, (ticket, _)| {
            bindings.iter().any(|(binding, active)| {
                *active
                    && &binding.config.attachment.mount_id == id
                    && binding.generation == ticket.operation.binding_generation
            })
        });
        Ok(())
    }
}

pub(super) fn current<'a>(state: &'a State, token: &str) -> io::Result<&'a Record> {
    state
        .record
        .as_ref()
        .filter(|record| record.progress.run_token.as_deref() == Some(token))
        .ok_or_else(|| io::Error::other("mount run was not adopted or was replaced"))
}

fn status(binding: &Binding, token: &str, boot: Option<MountStartup>) -> MountAttachmentStatus {
    MountAttachmentStatus {
        mount_id: binding.config.attachment.mount_id.clone(),
        guest_path: binding.config.attachment.guest_path.clone(),
        startup: binding.config.attachment.startup,
        boot_startup: boot,
        run_token: Some(token.into()),
        binding_generation: Some(binding.generation),
        initial: MountInitialState::Pending,
        health: MountHealth::Pending,
        completed_revision: None,
        completed_at_ms: None,
        error: None,
    }
}

fn outbound<'a>(bindings: impl Iterator<Item = &'a Binding>) -> BTreeMap<String, u64> {
    bindings
        .filter(|binding| binding.config.attachment.direction != Direction::HostToVm)
        .map(|binding| {
            (
                binding.config.attachment.mount_id.clone(),
                binding.generation,
            )
        })
        .collect()
}
