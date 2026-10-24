use serde::{Deserialize, Serialize};

/// Selects whether a mount's initial reconciliation delays the next workload boot.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountStartup {
    #[default]
    Background,
    Blocking,
}

impl MountStartup {
    pub fn is_background(&self) -> bool {
        *self == Self::Background
    }
}
