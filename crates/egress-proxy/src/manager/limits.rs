use nix::sys::resource::{Resource, getrlimit, setrlimit};

/// Soft open-file limit the proxy asks for, capped by the hard limit.
const OPEN_FILES: u64 = 65536;

/// Raises the soft open-file limit: every proxied connection holds two descriptors, and the
/// common default of 1024 runs out with a few busy guests.
pub(super) fn raise_open_files() {
    if let Ok((soft, hard)) = getrlimit(Resource::RLIMIT_NOFILE) {
        let wanted = OPEN_FILES.min(hard);
        if soft < wanted {
            let _ = setrlimit(Resource::RLIMIT_NOFILE, wanted, hard);
        }
    }
}
