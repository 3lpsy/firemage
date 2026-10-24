use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MemoryManagement {
    /// Return unused guest pages through the kernel's virtio balloon driver.
    pub reclaim: bool,
}

impl MemoryManagement {
    pub fn is_empty(&self) -> bool {
        !self.reclaim
    }
}

#[cfg(test)]
#[path = "../tests/memory_management_tests.rs"]
mod tests;
