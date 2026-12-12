use crate::{
    VmLogNotice, read,
    segments::{Limits, VmLog},
};
use firemage_vm_log_layer::VmLogSink;
use firemage_wire_vm_log::{VmId, VmLogFilter, VmLogPage, VmLogRecord, VmLogSummary};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::broadcast;

pub const DEFAULT_CAP: u64 = 128 * 1024 * 1024;
pub const DEFAULT_SEGMENT: u64 = 16 * 1024 * 1024;
/// Deleted VMs remembered so a late event cannot recreate their directory.
const PURGED_REMEMBERED: usize = 4096;
const NOTICE_CAPACITY: usize = 1024;

/// Every VM's log under one root. Cheap to clone; does no I/O until a VM is first touched.
#[derive(Clone)]
pub struct VmLogs {
    inner: Arc<Inner>,
}

struct Inner {
    root: PathBuf,
    limits: Limits,
    state: Mutex<State>,
    notices: broadcast::Sender<VmLogNotice>,
}

#[derive(Default)]
struct State {
    logs: HashMap<VmId, Arc<Mutex<VmLog>>>,
    purged: HashSet<VmId>,
    purge_order: VecDeque<VmId>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl VmLogs {
    pub fn new(root: PathBuf) -> Self {
        Self::with_limits(root, DEFAULT_CAP, DEFAULT_SEGMENT)
    }

    /// A store that rotates `segment`-sized files and keeps each VM under `cap` bytes.
    pub fn with_limits(root: PathBuf, cap: u64, segment: u64) -> Self {
        Self {
            inner: Arc::new(Inner {
                root,
                limits: Limits {
                    cap,
                    segment: segment.min(cap),
                },
                state: Mutex::default(),
                notices: broadcast::channel(NOTICE_CAPACITY).0,
            }),
        }
    }

    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    pub fn cap(&self) -> u64 {
        self.inner.limits.cap
    }

    /// Live notices for every VM; a tail filters by VM and treats `Lagged` as a reset.
    pub fn subscribe(&self) -> broadcast::Receiver<VmLogNotice> {
        self.inner.notices.subscribe()
    }

    /// One page of matching records. Blocking: async callers use `spawn_blocking`.
    pub fn query(&self, vm: &VmId, filter: &VmLogFilter) -> io::Result<VmLogPage> {
        let (snapshot, bytes) = self.snapshot(vm)?;
        let (records, next) = read::page(&snapshot, filter)?;
        Ok(VmLogPage {
            records,
            next,
            bytes,
            cap: self.cap(),
        })
    }

    /// Counts for the filter bar. Blocking, and reads the whole log.
    pub fn summary(&self, vm: &VmId, filter: &VmLogFilter) -> io::Result<VmLogSummary> {
        let (snapshot, bytes) = self.snapshot(vm)?;
        Ok(VmLogSummary {
            bytes,
            cap: self.cap(),
            ..read::summary(&snapshot, filter)?
        })
    }

    /// Removes a VM's records and returns the bytes freed; later records keep their numbering.
    pub fn clear(&self, vm: &VmId) -> io::Result<u64> {
        let Some(log) = self.log(vm) else {
            return Ok(0);
        };
        let removed = lock(&log).clear()?;
        let _ = self.inner.notices.send(VmLogNotice::Cleared(vm.clone()));
        Ok(removed)
    }

    /// Deletes a VM's log with the VM. Events that arrive later are dropped.
    pub fn purge(&self, vm: &VmId) -> io::Result<()> {
        let log = {
            let mut state = lock(&self.inner.state);
            if state.purged.insert(vm.clone()) {
                state.purge_order.push_back(vm.clone());
            }
            if state.purge_order.len() > PURGED_REMEMBERED
                && let Some(oldest) = state.purge_order.pop_front()
            {
                state.purged.remove(&oldest);
            }
            state.logs.remove(vm)
        };
        // An append in progress finishes before the flag is set and the directory goes.
        if let Some(log) = log {
            lock(&log).is_purged = true;
        }
        match fs::remove_dir_all(self.directory(vm)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let _ = self.inner.notices.send(VmLogNotice::Purged(vm.clone()));
        Ok(())
    }

    /// Deletes the logs of VMs `is_known` rejects, such as ones deleted while the daemon was
    /// down. Returns how many it removed.
    pub fn retain(&self, is_known: impl Fn(&VmId) -> bool) -> io::Result<usize> {
        let entries = match fs::read_dir(&self.inner.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let mut removed = 0;
        for entry in entries {
            let name = entry?.file_name();
            let Some(vm) = name.to_str().and_then(VmId::parse) else {
                continue;
            };
            if !is_known(&vm) {
                self.purge(&vm)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn directory(&self, vm: &VmId) -> PathBuf {
        self.inner.root.join(vm.as_str())
    }

    /// The VM's log, created unloaded on first use; `None` once purged.
    fn log(&self, vm: &VmId) -> Option<Arc<Mutex<VmLog>>> {
        let mut state = lock(&self.inner.state);
        if state.purged.contains(vm) {
            return None;
        }
        let directory = self.directory(vm);
        Some(
            state
                .logs
                .entry(vm.clone())
                .or_insert_with(|| Arc::new(Mutex::new(VmLog::new(directory))))
                .clone(),
        )
    }

    fn snapshot(&self, vm: &VmId) -> io::Result<(read::Snapshot, u64)> {
        let Some(log) = self.log(vm) else {
            return Ok((Vec::new(), 0));
        };
        let mut log = lock(&log);
        Ok((log.snapshot()?, log.bytes()?))
    }
}

impl VmLogSink for VmLogs {
    fn append(&self, vm: &VmId, record: VmLogRecord) -> io::Result<()> {
        let Some(log) = self.log(vm) else {
            return Ok(());
        };
        let mut log = lock(&log);
        if log.is_purged {
            return Ok(());
        }
        let record = log.append(record, self.inner.limits)?;
        drop(log);
        let _ = self
            .inner
            .notices
            .send(VmLogNotice::Record(vm.clone(), Arc::new(record)));
        Ok(())
    }
}
