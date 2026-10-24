mod control;
pub use control::{freeze, initialize, is_frozen, ready, session_group, workload};

mod service;
pub use service::serve;

mod flush;
pub use flush::request as flush;

mod endpoint;
mod mountinfo;
mod read_only;
mod registry;
mod replacement;
mod root_permissions;
mod shutdown_admission;
mod shutdown_tasks;
mod topology;
mod workload_finish;
mod workload_shutdown;
pub(crate) mod workload_signals;
mod workload_wait;
pub(crate) use flush::watch;
pub(crate) use registry::Registry;
pub(crate) use root_permissions::{Operations as RootOperations, System as RootSystem};
pub(crate) use service::serve_listener;
pub(crate) use shutdown_admission::Admission as ShutdownAdmission;

#[cfg(test)]
pub(crate) use root_permissions::Metadata as RootMetadata;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "tests/root_permissions_tests.rs"]
mod root_permissions_tests;

mod renewal;
