use crate::Runtime;
use std::path::PathBuf;

/// Active pcap file of a scope: `runs/<run>/network.pcap` for a Job run, `<vm>/network.pcap`
/// for a Persistent VM; the previous ring half is the same name with `.1` appended.
impl Runtime {
    pub(crate) fn pcap_path(&self, vm_id: &str, run: Option<&str>) -> PathBuf {
        match run {
            Some(run) => self.run_directory(vm_id, run).join("network.pcap"),
            None => self.directory(vm_id).join("network.pcap"),
        }
    }
    pub(crate) fn pcap_bytes(&self, vm_id: &str, run: Option<&str>) -> u64 {
        firemage_netmon::pcap::on_disk_bytes(&self.pcap_path(vm_id, run))
    }
    /// Removes both ring halves; a missing file is not an error.
    pub(crate) fn remove_pcap(&self, vm_id: &str, run: Option<&str>) -> bool {
        let active = self.pcap_path(vm_id, run);
        let previous = previous_half(&active);
        let mut removed = false;
        for path in [active, previous] {
            removed |= std::fs::remove_file(path).is_ok();
        }
        removed
    }
}
pub(crate) fn previous_half(active: &std::path::Path) -> PathBuf {
    let mut name = active.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}
