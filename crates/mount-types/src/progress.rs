use crate::{MountStartup, is_absolute_path, is_sync_token};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_MOUNT_STATUS_BINDINGS: usize = 32;
pub const MAX_PUBLIC_MOUNT_STATUS_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountInitialState {
    #[default]
    Pending,
    Complete,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountHealth {
    #[default]
    Pending,
    Syncing,
    Healthy,
    Retrying,
    Disconnected,
    Failed,
    Suspended,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountRunPhase {
    #[default]
    Unavailable,
    Preparing,
    Active,
    Suspended,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountStatusAvailability {
    Current,
    Stopped,
    #[default]
    Unavailable,
    Stale,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountErrorCode {
    SourceUnavailable,
    SyncRetrying,
    BindingUnavailable,
    RestartRequired,
    Removed,
}

impl MountErrorCode {
    pub fn message(self) -> &'static str {
        match self {
            Self::SourceUnavailable => "Mount source is unavailable. Reconnection is pending.",
            Self::SyncRetrying => "Mount synchronization is retrying.",
            Self::BindingUnavailable => "Mount binding is unavailable.",
            Self::RestartRequired => "Stop and start with a compatible guest helper.",
            Self::Removed => "Mount attachment was removed or its access was revoked.",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountProgressError {
    pub code: MountErrorCode,
    pub message: String,
}

impl MountProgressError {
    pub fn new(code: MountErrorCode) -> Self {
        Self {
            code,
            message: code.message().into(),
        }
    }

    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.message != self.code.message() {
            return Err("mount status requires a fixed public error message".into());
        }
        Ok(())
    }
}

/// Public progress contains guest identities and health, without source or credential details.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountAttachmentStatus {
    pub mount_id: String,
    pub guest_path: String,
    pub startup: MountStartup,
    pub boot_startup: Option<MountStartup>,
    pub run_token: Option<String>,
    pub binding_generation: Option<u64>,
    pub initial: MountInitialState,
    pub health: MountHealth,
    pub completed_revision: Option<u64>,
    pub completed_at_ms: Option<u64>,
    pub error: Option<MountProgressError>,
}

impl MountAttachmentStatus {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.mount_id.is_empty()
            || self.mount_id.len() > 128
            || self.mount_id.chars().any(char::is_control)
            || !is_absolute_path(&self.guest_path)
            || self.guest_path == "/"
            || self
                .run_token
                .as_deref()
                .is_some_and(|token| !is_sync_token(token))
            || self.binding_generation == Some(0)
        {
            return Err("invalid mount attachment status identity".into());
        }
        if self.initial == MountInitialState::Complete
            && (self.run_token.is_none()
                || self.binding_generation.is_none()
                || self.completed_revision.is_none()
                || self.completed_at_ms.is_none())
        {
            return Err("completed mount status lacks reconciliation identity".into());
        }
        if let Some(error) = &self.error {
            error.ensure_valid()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmMountStatus {
    pub availability: MountStatusAvailability,
    pub phase: MountRunPhase,
    pub run_token: Option<String>,
    pub mounts: Vec<MountAttachmentStatus>,
}

impl VmMountStatus {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.mounts.len() > MAX_MOUNT_STATUS_BINDINGS
            || self
                .run_token
                .as_deref()
                .is_some_and(|token| !is_sync_token(token))
            || (self.availability == MountStatusAvailability::Current && self.run_token.is_none())
        {
            return Err("invalid mount progress view".into());
        }
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for mount in &self.mounts {
            mount.ensure_valid()?;
            if !ids.insert(&mount.mount_id) || !paths.insert(&mount.guest_path) {
                return Err("duplicate mount progress binding".into());
            }
            if self.availability == MountStatusAvailability::Current
                && mount.run_token != self.run_token
            {
                return Err("mount progress belongs to a different run".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/progress_tests.rs"]
mod tests;
