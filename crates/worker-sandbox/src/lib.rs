mod launch;
mod process;
mod security;
mod spawner;
pub use launch::{launch, launch_private_bus};
pub use process::WorkerProcess;
pub use security::{confine, confine_private_bus, confine_usbfs};
pub use spawner::spawn_die_with_parent;

#[derive(Clone, Copy)]
pub enum WorkerProgram {
    ServiceMap,
    Hardware,
    Usbfs,
    IdentityImport,
    IdentitySsh,
    IdentityTls,
}
pub struct LaunchConfig {
    pub uid: u32,
    pub gid: u32,
    pub program: WorkerProgram,
    pub cgroup_fd: Option<std::os::fd::RawFd>,
    /// Labels the worker's relayed stderr in the parent's log.
    pub label: firemage_logging::WorkerLabel,
}

pub mod channel;

mod private_bus;

mod libraries;

mod ssh_backend;
