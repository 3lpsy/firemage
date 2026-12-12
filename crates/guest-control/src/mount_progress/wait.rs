use firemage_mount_types::{
    MountHealth, MountInitialState, MountRunPhase, MountStatusAvailability, VmMountStatus,
};

pub(super) const UNKNOWN: u8 = 3;
pub(super) const UNAVAILABLE: u8 = 5;
pub(super) type Failure = (u8, &'static str);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    run_token: String,
    bindings: Vec<(String, String, u64)>,
}

impl Selection {
    pub(super) fn new(status: &VmMountStatus, path: Option<&str>) -> Result<Self, Failure> {
        ensure_usable(status)?;
        let bindings = status
            .mounts
            .iter()
            .filter(|mount| path.is_none_or(|path| mount.guest_path == path))
            .map(|mount| {
                Ok((
                    mount.mount_id.clone(),
                    mount.guest_path.clone(),
                    mount
                        .binding_generation
                        .ok_or((UNAVAILABLE, "Mount binding identity is unavailable."))?,
                ))
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        if path.is_some() && bindings.is_empty() {
            return Err((UNKNOWN, "Unknown mount attachment."));
        }
        Ok(Self {
            run_token: status
                .run_token
                .clone()
                .ok_or((UNAVAILABLE, "Mount run identity is unavailable."))?,
            bindings,
        })
    }

    pub(super) fn is_complete(&self, status: &VmMountStatus) -> Result<bool, Failure> {
        ensure_usable(status)?;
        if status.run_token.as_deref() != Some(&self.run_token) {
            return Err((UNAVAILABLE, "Mount run was replaced."));
        }
        let mut complete = true;
        for (id, path, generation) in &self.bindings {
            let mount = status
                .mounts
                .iter()
                .find(|mount| &mount.mount_id == id && &mount.guest_path == path)
                .ok_or((UNKNOWN, "Mount attachment was removed or replaced."))?;
            if mount.binding_generation != Some(*generation) {
                return Err((UNKNOWN, "Mount attachment was replaced."));
            }
            if matches!(mount.health, MountHealth::Failed | MountHealth::Suspended) {
                return Err((UNAVAILABLE, "Mount attachment is unavailable or suspended."));
            }
            if mount.error.as_ref().is_some_and(|error| {
                matches!(
                    error.code,
                    firemage_mount_types::MountErrorCode::BindingUnavailable
                        | firemage_mount_types::MountErrorCode::Removed
                        | firemage_mount_types::MountErrorCode::RestartRequired
                )
            }) {
                return Err((UNAVAILABLE, "Mount attachment is unavailable."));
            }
            complete &= mount.initial == MountInitialState::Complete;
        }
        Ok(complete)
    }
}

fn ensure_usable(status: &VmMountStatus) -> Result<(), Failure> {
    if status.availability != MountStatusAvailability::Current
        || status.phase == MountRunPhase::Unavailable
    {
        return Err((UNAVAILABLE, "Mount status is unavailable for this run."));
    }
    if status.phase == MountRunPhase::Suspended {
        return Err((UNAVAILABLE, "Mount synchronization is suspended."));
    }
    Ok(())
}
