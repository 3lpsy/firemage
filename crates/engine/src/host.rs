use firemage_runtime::Runtime;
use firemage_wire::{HostSummary, VmCounts};

/// Host overview: `None` owner is the administrator view, `Some(owner)` sees only that owner's
/// VMs and networks and no user count.
pub async fn summary(runtime: &Runtime, owner: Option<&str>) -> anyhow::Result<HostSummary> {
    let mut vms = VmCounts::default();
    for vm in firemage_queries::vms(&runtime.db, owner).await? {
        vms.add(&vm.state);
    }
    let networks = runtime.networks(owner).await?.len();
    let users = match owner {
        None => Some(firemage_queries::users(&runtime.db).await?.len()),
        Some(_) => None,
    };
    let memory = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let read_memory = |key: &str| {
        memory
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|value| value.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    Ok(HostSummary {
        version: env!("CARGO_PKG_VERSION").into(),
        uptime_seconds: None,
        kvm_available: firemage_doctor::is_kvm_available(),
        cpus: std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1),
        memory_total_bytes: read_memory("MemTotal:"),
        memory_available_bytes: read_memory("MemAvailable:"),
        vms,
        networks,
        users,
        findings: Vec::new(),
        storage: if owner.is_none() {
            Some(crate::host_storage::usage(&runtime.config).await?)
        } else {
            None
        },
    })
}
