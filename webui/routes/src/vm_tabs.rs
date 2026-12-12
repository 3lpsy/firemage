/// Sub tabs grouped under Overview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverviewTab {
    #[default]
    Resources,
    Isolation,
    Configuration,
}
/// Sub tabs grouped under Network; each selects the event kinds its table lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkTab {
    #[default]
    Flows,
    Proxy,
    Tunnels,
    Dns,
    Service,
}
/// Sub tabs grouped under Storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StorageTab {
    #[default]
    Attachments,
    Mounts,
    Volumes,
    RootDisk,
}
/// Sub tabs grouped under Egress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EgressTab {
    #[default]
    Policy,
    Proxy,
    Rules,
    Socks,
    Tunnels,
}
/// Sub tabs grouped under Boot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BootTab {
    #[default]
    Userdata,
    Configuration,
    SeedDisk,
    MemoryManagement,
    Files,
}
/// Sub tabs grouped under Advanced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdvancedTab {
    #[default]
    Metadata,
    FirecrackerLogs,
    FirecrackerApi,
}
/// Sub tabs grouped under Logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogsTab {
    #[default]
    VmLogs,
    Serial,
}
