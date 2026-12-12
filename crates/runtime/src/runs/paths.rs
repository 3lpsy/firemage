use crate::Runtime;
use firemage_wire::VmSpec;
use std::{collections::BTreeMap, path::PathBuf};

/// Writable disks and log directory one boot uses: the VM directory for a Persistent VM,
/// a `runs/<run>` clone set for a Job. Read-only drives are always shared from the VM dir.
pub(crate) struct RunDisks {
    pub root: PathBuf,
    /// Drive id to host path, in definition order.
    pub drives: BTreeMap<String, PathBuf>,
    pub logs: PathBuf,
}

pub(crate) fn drive_file(id: &str) -> String {
    format!("drive-{id}.img")
}

impl Runtime {
    pub(crate) fn run_directory(&self, vm_id: &str, run_id: &str) -> PathBuf {
        firemage_runtime_host::Core::run_directory(self, vm_id, run_id)
    }
    /// Persistent layout: live disks and logs directly in the VM directory.
    pub(crate) fn persistent_disks(&self, vm_id: &str, spec: &VmSpec) -> RunDisks {
        let dir = self.directory(vm_id);
        RunDisks {
            root: dir.join("rootfs.ext4"),
            drives: spec
                .drives
                .iter()
                .map(|drive| (drive.id.clone(), dir.join(drive_file(&drive.id))))
                .collect(),
            logs: dir,
        }
    }
    /// Job layout: the run's clone of the base and of every writable drive, logs beside them.
    pub(crate) fn run_disks(&self, vm_id: &str, run_id: &str, spec: &VmSpec) -> RunDisks {
        let dir = self.directory(vm_id);
        let run = self.run_directory(vm_id, run_id);
        RunDisks {
            root: run.join("disk.ext4"),
            drives: spec
                .drives
                .iter()
                .map(|drive| {
                    let name = drive_file(&drive.id);
                    let path = if drive.read_only {
                        dir.join(&name)
                    } else {
                        run.join(&name)
                    };
                    (drive.id.clone(), path)
                })
                .collect(),
            logs: run,
        }
    }
}
