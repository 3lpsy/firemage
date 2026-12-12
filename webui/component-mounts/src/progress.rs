use firemage_mount_types::{
    MountAttachmentStatus, MountHealth, MountInitialState, MountRunPhase, MountStartup,
    MountStatusAvailability, VmMountStatus,
};

pub(crate) fn startup_label(mode: MountStartup) -> &'static str {
    match mode {
        MountStartup::Background => "Background",
        MountStartup::Blocking => "Wait for initial sync",
    }
}

pub(crate) fn boot_label(
    view: Option<&VmMountStatus>,
    row: Option<&MountAttachmentStatus>,
    next: MountStartup,
) -> String {
    match (view, row) {
        (Some(view), Some(row)) if view.availability == MountStatusAvailability::Current => row
            .boot_startup
            .map(|mode| startup_label(mode).to_owned())
            .unwrap_or_else(|| "Attached after boot".into()),
        (Some(view), _) if view.availability == MountStatusAvailability::Stopped => {
            format!("Next boot: {}", startup_label(next))
        }
        _ => "Unknown".into(),
    }
}

pub(crate) fn next_boot_label(
    view: Option<&VmMountStatus>,
    row: Option<&MountAttachmentStatus>,
    next: MountStartup,
) -> Option<String> {
    if view.is_some_and(|view| view.availability == MountStatusAvailability::Stopped) {
        return None;
    }
    if view.is_some_and(|view| view.availability == MountStatusAvailability::Current)
        && row.is_some_and(|row| row.boot_startup == Some(next))
    {
        return None;
    }
    Some(format!("Next boot: {}", startup_label(next)))
}

pub fn sync_label(
    view: Option<&VmMountStatus>,
    row: Option<&MountAttachmentStatus>,
) -> &'static str {
    let Some(view) = view else {
        return "Unavailable";
    };
    match view.availability {
        MountStatusAvailability::Stopped => return "Idle",
        MountStatusAvailability::Unavailable => return "Unavailable",
        MountStatusAvailability::Stale => return "Stale",
        MountStatusAvailability::Current => {}
    }
    if view.phase == MountRunPhase::Suspended {
        return "Suspended";
    }
    let Some(row) = row else {
        return "Unavailable";
    };
    match row.health {
        MountHealth::Pending => "Pending",
        MountHealth::Syncing if row.initial == MountInitialState::Complete => "Ready",
        MountHealth::Syncing => "Syncing",
        MountHealth::Healthy => {
            if row.initial == MountInitialState::Complete {
                "Ready"
            } else {
                "Syncing"
            }
        }
        MountHealth::Retrying => "Retrying",
        MountHealth::Disconnected => "Reconnecting",
        MountHealth::Failed => "Needs attention",
        MountHealth::Suspended => "Suspended",
    }
}

/// Routine scans stay ready; known changes retain a syncing state through commit.
pub fn sync_label_with_activity(
    view: Option<&VmMountStatus>,
    row: Option<&MountAttachmentStatus>,
    activity: Option<&firemage_mount_types::SyncActivity>,
) -> &'static str {
    let label = sync_label(view, row);
    if label == "Ready"
        && row.is_some_and(|row| row.health == MountHealth::Syncing)
        && activity.is_some_and(|activity| {
            activity.operations_total.is_some_and(|count| count > 0)
                && matches!(
                    activity.phase,
                    firemage_mount_types::SyncPhase::Staging
                        | firemage_mount_types::SyncPhase::Applying
                        | firemage_mount_types::SyncPhase::Committing
                )
        })
    {
        "Syncing"
    } else {
        label
    }
}
