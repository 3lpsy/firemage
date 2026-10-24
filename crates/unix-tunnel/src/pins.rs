use crate::{decide::PinnedPeer, inspect::Inspection};
use std::{
    collections::HashMap,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

// Grants are capped at 64 and hardware adds two sockets, so this bound is never reached in use.
const LIMIT: usize = 128;

struct Pinned {
    peer: PinnedPeer,
    _leaf: OwnedFd,
}

static PINS: LazyLock<Mutex<HashMap<PathBuf, Pinned>>> = LazyLock::new(Default::default);
static FAILURES: LazyLock<Mutex<HashMap<PathBuf, String>>> = LazyLock::new(Default::default);

pub(crate) fn pinned(path: &Path) -> Option<PinnedPeer> {
    PINS.lock().unwrap().get(path).map(|pin| pin.peer)
}

/// Pins a discovered peer only after a fully verified connection; memory only, so a restart
/// rediscovers.
pub(crate) fn store(inspection: Inspection, uid: u32) {
    let mut pins = PINS.lock().unwrap();
    if pins.len() >= LIMIT && !pins.contains_key(&inspection.facts.path) {
        return;
    }
    let peer = PinnedPeer {
        device: inspection.facts.device,
        inode: inspection.facts.inode,
        uid,
    };
    pins.insert(
        inspection.facts.path,
        Pinned {
            peer,
            _leaf: inspection.leaf,
        },
    );
}

pub(crate) fn record_failure(path: &Path, detail: String) {
    let mut failures = FAILURES.lock().unwrap();
    if failures.len() < LIMIT || failures.contains_key(path) {
        failures.insert(path.into(), detail);
    }
}

pub(crate) fn clear_failure(path: &Path) {
    FAILURES.lock().unwrap().remove(path);
}

/// The detailed reason the last connection to `path` failed; host diagnostics only, never
/// shown to VM owners.
pub fn last_failure(path: &Path) -> Option<String> {
    FAILURES.lock().unwrap().get(path).cloned()
}
