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
