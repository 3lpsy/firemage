use firemage_wire_vm_log::VmLogSource;

/// Module-path words and the source they imply, most specific first.
const WORDS: [(&str, VmLogSource); 24] = [
    ("mount", VmLogSource::Mount),
    ("egress", VmLogSource::Egress),
    ("socks", VmLogSource::Egress),
    ("outbound", VmLogSource::Egress),
    ("netmon", VmLogSource::Network),
    ("network", VmLogSource::Network),
    ("snapshot", VmLogSource::Snapshot),
    ("memory_reclaim", VmLogSource::Snapshot),
    ("hardware", VmLogSource::Hardware),
    ("svcmap", VmLogSource::Service),
    ("unix_tunnel", VmLogSource::Service),
    ("credential", VmLogSource::Credentials),
    ("identit", VmLogSource::Credentials),
    ("secret", VmLogSource::Credentials),
    ("shell", VmLogSource::Shell),
    ("terminal", VmLogSource::Shell),
    ("rootfs", VmLogSource::Disk),
    ("volume", VmLogSource::Disk),
    ("output_disk", VmLogSource::Disk),
    ("guest", VmLogSource::Agent),
    ("vm_config", VmLogSource::Config),
    ("edit", VmLogSource::Config),
    ("prepare", VmLogSource::Boot),
    ("launch", VmLogSource::Boot),
];

/// The source an event's module path implies when neither it nor its spans name one, such as
/// `firemage_runtime::mounts::live` for `mount`. `None` leaves the default to the caller.
pub fn source_for_target(target: &str) -> Option<VmLogSource> {
    let path = target.strip_prefix("firemage_").unwrap_or(target);
    WORDS
        .iter()
        .find(|(word, _)| path.split("::").any(|part| part.contains(word)))
        .map(|(_, source)| *source)
        .or_else(|| path.starts_with("server").then_some(VmLogSource::Api))
}
