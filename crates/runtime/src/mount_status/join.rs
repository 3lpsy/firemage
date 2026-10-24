use super::authority::Authority;
use crate::guest_control::MountRunIdentity;
use firemage_mount_types::{
    AttachmentDefinition, MountAttachmentStatus, MountErrorCode, MountHealth, MountInitialState,
    MountProgressError, MountRunPhase, MountStatusAvailability, VmMountStatus,
};

pub(super) fn unavailable(
    attachments: &[AttachmentDefinition],
    availability: MountStatusAvailability,
    code: Option<MountErrorCode>,
) -> VmMountStatus {
    VmMountStatus {
        availability,
        phase: MountRunPhase::Unavailable,
        run_token: None,
        mounts: attachments
            .iter()
            .map(|attachment| pending(attachment, code))
            .collect(),
    }
}

fn pending(
    attachment: &AttachmentDefinition,
    code: Option<MountErrorCode>,
) -> MountAttachmentStatus {
    MountAttachmentStatus {
        mount_id: attachment.mount_id.clone(),
        guest_path: attachment.guest_path.clone(),
        startup: attachment.startup,
        boot_startup: None,
        run_token: None,
        binding_generation: None,
        initial: MountInitialState::Pending,
        health: if code.is_some() {
            MountHealth::Disconnected
        } else {
            MountHealth::Pending
        },
        completed_revision: None,
        completed_at_ms: None,
        error: code.map(MountProgressError::new),
    }
}

pub(super) fn suspended(
    attachments: &[AttachmentDefinition],
    run: &MountRunIdentity,
) -> VmMountStatus {
    let mut status = unavailable(attachments, MountStatusAvailability::Current, None);
    status.phase = MountRunPhase::Suspended;
    status.run_token = Some(run.run_token.clone());
    for progress in &mut status.mounts {
        progress.run_token = Some(run.run_token.clone());
        progress.binding_generation = run
            .current_bindings
            .iter()
            .find(|binding| {
                binding.config.attachment.mount_id == progress.mount_id
                    && binding.config.attachment.guest_path == progress.guest_path
            })
            .map(|binding| binding.generation);
        progress.health = MountHealth::Suspended;
    }
    status
}

// Completion belongs to the persisted run and current binding, never just a matching path.
pub(super) fn joined(
    attachments: &[AttachmentDefinition],
    authority: &[Authority],
    run: &MountRunIdentity,
    guest: &VmMountStatus,
) -> VmMountStatus {
    if guest.availability != MountStatusAvailability::Current
        || guest.run_token.as_deref() != Some(run.run_token.as_str())
        || guest.phase != run.phase
    {
        return unavailable(
            attachments,
            MountStatusAvailability::Stale,
            Some(MountErrorCode::BindingUnavailable),
        );
    }
    let mut status = VmMountStatus {
        availability: MountStatusAvailability::Current,
        phase: run.phase,
        run_token: Some(run.run_token.clone()),
        mounts: vec![],
    };
    for (attachment, authorized) in attachments.iter().zip(authority) {
        let binding = run.current_bindings.iter().find(|binding| {
            binding.config.attachment.is_data_binding_equal(attachment)
                && authorized.row.as_ref().is_some_and(|row| {
                    serde_json::from_str::<firemage_mount_types::MountDefinition>(&row.spec)
                        .is_ok_and(|definition| {
                            definition.limits == binding.config.limits
                                && definition.filter() == binding.config.filter()
                        })
                })
        });
        let boot = run.boot_bindings.iter().find(|binding| {
            binding.mount_id == attachment.mount_id && binding.guest_path == attachment.guest_path
        });
        let progress = binding.and_then(|binding| {
            guest.mounts.iter().find(|progress| {
                progress.mount_id == attachment.mount_id
                    && progress.guest_path == attachment.guest_path
                    && progress.binding_generation == Some(binding.generation)
                    && progress.run_token.as_deref() == Some(run.run_token.as_str())
            })
        });
        let code = authorized.error.or_else(|| {
            progress
                .is_none()
                .then_some(MountErrorCode::BindingUnavailable)
        });
        let mut progress = if code.is_none() {
            progress.expect("validated progress").clone()
        } else {
            pending(attachment, code)
        };
        progress.startup = attachment.startup;
        progress.boot_startup = boot.map(|boot| boot.startup);
        progress.run_token = Some(run.run_token.clone());
        progress.binding_generation = binding.map(|binding| binding.generation);
        if run.phase == MountRunPhase::Suspended && progress.error.is_none() {
            progress.health = MountHealth::Suspended;
        }
        status.mounts.push(progress);
    }
    status
}
