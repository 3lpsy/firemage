use super::{MountInit, VmSpec};

pub const GUEST_AGENT_PATH: &str = "/usr/local/bin/firemage-guest";
pub const SEEDED_GUEST_AGENT_PATH: &str = "/firemage/input/firemage/firemage-guest";

/// Shared requirements for complete VM definitions and unfinished editor forms.
#[derive(Clone, Copy, Debug, Default)]
pub struct GuestAgentFeatures {
    pub raw_usb: bool,
    pub terminal_sessions: bool,
    pub synchronized_folders: bool,
    pub managed_mount_initialization: bool,
    pub persistent_volumes: bool,
    pub ipv6_network_setup: bool,
}

impl GuestAgentFeatures {
    pub fn reasons(self) -> Vec<&'static str> {
        [
            (self.raw_usb, "Raw USB"),
            (self.terminal_sessions, "Terminal sessions"),
            (self.synchronized_folders, "Synchronized folders"),
            (
                self.managed_mount_initialization,
                "Managed mount initialization",
            ),
            (self.persistent_volumes, "Persistent volumes"),
            (self.ipv6_network_setup, "IPv6 network setup"),
        ]
        .into_iter()
        .filter_map(|(enabled, reason)| enabled.then_some(reason))
        .collect()
    }
}

impl VmSpec {
    /// Features that need the guest helper, including one-shot boot setup.
    pub fn guest_agent_reasons(&self) -> Vec<&'static str> {
        GuestAgentFeatures {
            raw_usb: false,
            terminal_sessions: self.web_terminal.is_some(),
            synchronized_folders: !self.mounts.is_empty(),
            managed_mount_initialization: self.mount_init == Some(MountInit::ManagedV1),
            persistent_volumes: !self.volumes.is_empty(),
            ipv6_network_setup: self
                .network
                .as_ref()
                .is_some_and(|network| network.address6.is_some()),
        }
        .reasons()
    }

    pub fn is_guest_agent_required(&self) -> bool {
        !self.guest_agent_reasons().is_empty()
    }

    pub fn is_guest_agent_enabled(&self) -> bool {
        self.guest_agent || self.is_guest_agent_required()
    }

    /// Volumes and IPv6 need the helper at boot, but do not need a resident control service.
    pub fn is_provisioned(&self) -> bool {
        self.socket.is_none()
            && (self.guest_agent
                || self.web_terminal.is_some()
                || !self.mounts.is_empty()
                || self.mount_init == Some(MountInit::ManagedV1))
    }

    pub fn guest_agent_path(&self) -> &'static str {
        if self.is_managed_oci() {
            SEEDED_GUEST_AGENT_PATH
        } else {
            GUEST_AGENT_PATH
        }
    }

    /// Custom disks supply their own helper and init integration.
    pub fn is_guest_agent_injected(&self) -> bool {
        self.is_managed_oci() && self.is_guest_agent_enabled()
    }
}

#[cfg(test)]
#[path = "tests/guest_agent_tests.rs"]
mod tests;
