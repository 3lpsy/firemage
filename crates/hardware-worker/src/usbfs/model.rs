use std::{fs::File, future::Future, pin::Pin, sync::Arc};

use anyhow::Result;
use firemage_usbfs_adapter::{Initial, UsbfsLayout};

use crate::RawUsbPhase;

pub struct UsbfsWorkerConfig {
    pub uid: u32,
    pub gid: u32,
    pub generation: u64,
    pub initial: Initial,
    pub cgroup_procs: Option<Arc<File>>,
}

/// Bound by the host to one exact connection; the child cannot supply selectors or mutation requests.
pub trait UsbfsObserver: Send + Sync {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<UsbfsLayout>> + Send + '_>>;
}

#[derive(Clone, Debug)]
pub struct UsbfsWorkerStatus {
    pub phase: RawUsbPhase,
    pub reason: Option<String>,
}

impl Default for UsbfsWorkerStatus {
    fn default() -> Self {
        Self {
            phase: RawUsbPhase::Running,
            reason: None,
        }
    }
}

impl UsbfsWorkerStatus {
    pub(super) fn fail(&mut self, error: impl std::fmt::Display) {
        self.phase = RawUsbPhase::Failed;
        self.reason = Some(
            error
                .to_string()
                .chars()
                .filter(|character| !character.is_control())
                .scan(0, |size, character| {
                    *size += character.len_utf8();
                    (*size <= 256).then_some(character)
                })
                .collect(),
        );
    }
}
