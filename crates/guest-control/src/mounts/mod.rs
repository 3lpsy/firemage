mod control;
pub use control::{freeze, initialize, is_frozen, ready, workload};

mod audit;
pub(crate) use audit::load as load_audit_interval;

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
mod shutdown_tasks;
mod topology;
mod workload_finish;
mod workload_shutdown;
mod workload_wait;
pub(crate) use flush::watch;
pub(crate) use registry::Registry;
pub(crate) use root_permissions::{Operations as RootOperations, System as RootSystem};
pub(crate) use service::serve_listener;

#[cfg(test)]
pub(crate) use root_permissions::Metadata as RootMetadata;

#[cfg(test)]
mod tests;

mod renewal;
