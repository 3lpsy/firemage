mod actions;
mod asset;
mod changes;
mod description;
mod guest_agent;
mod maintenance;
mod memory_management;
mod mount_retry;
mod retention;
mod rootfs_change;
mod spec;
mod updates;
mod userdata;
mod validate;
mod volume;
pub use actions::*;
pub use asset::*;
pub use changes::*;
pub use description::MAX_DESCRIPTION_CHARS;
pub use guest_agent::{GUEST_AGENT_PATH, GuestAgentFeatures, SEEDED_GUEST_AGENT_PATH};
pub use maintenance::*;
pub use memory_management::*;
pub use mount_retry::*;
pub use retention::*;
pub use spec::*;
pub use updates::*;
pub use userdata::*;
pub use volume::*;

#[cfg(test)]
mod tests;

mod stopping;
pub use stopping::{VmStopOperation, VmStopPhase};
mod shutdown;
pub use shutdown::{VmShutdownOperation, VmShutdownPhase};
