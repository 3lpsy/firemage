use super::mountinfo::Snapshot;
use firemage_mount_types::RESERVED_GUEST_DIRECTORIES;
use std::{
    collections::BTreeMap,
    fs::File,
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
};

pub(super) struct Topology {
    snapshot: Snapshot,
    baseline: u64,
    protected: Vec<File>,
    managed: BTreeMap<u64, u64>,
}

impl Topology {
    pub(super) fn read() -> io::Result<Self> {
        Self::read_with_views(None)
    }

    pub(super) fn read_with_views(views: Option<&super::read_only::Views>) -> io::Result<Self> {
        let snapshot = Snapshot::read()?;
        let managed = views
            .map(|views| views.validate(&snapshot))
            .transpose()?
            .unwrap_or_default();
        let namespace_root = File::open("/")?;
        let baseline = mount_id(&namespace_root)?;
        if snapshot
            .records
            .get(&baseline)
            .is_none_or(|record| record.point != b"/")
        {
            return Err(io::Error::other(
                "guest namespace root is missing from mount topology",
            ));
        }
        let mut protected = vec![namespace_root];
        for path in RESERVED_GUEST_DIRECTORIES
            .into_iter()
            .chain(["/run/firemage-mount-status"])
        {
            match std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(path)
            {
                Ok(directory) => protected.push(directory),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Self {
            snapshot,
            baseline,
            protected,
            managed,
        })
    }

    pub(super) fn open(&self, path: &str) -> io::Result<File> {
        crate::control::directory_checked(path, false, |directory| self.ensure_supported(directory))
    }

    pub(super) fn ensure_supported(&self, directory: &File) -> io::Result<()> {
        let id = mount_id(directory)?;
        self.ensure_mount_supported(id)
    }

    fn ensure_mount_supported(&self, id: u64) -> io::Result<()> {
        let record =
            self.snapshot.records.get(&id).ok_or_else(|| {
                io::Error::other("guest directory mount ID is missing from topology")
            })?;
        if id != self.baseline && record.root != b"/" && !self.managed.contains_key(&id) {
            return Err(io::Error::other(
                "guest mount destination traverses a subtree bind mount",
            ));
        }
        if self.snapshot.records.iter().any(|(other_id, other)| {
            other.device == record.device
                && other.point != record.point
                && !self.managed.contains_key(other_id)
                && self.managed.get(&id) != Some(other_id)
        }) {
            return Err(io::Error::other(
                "guest mount destination traverses an aliased filesystem",
            ));
        }
        Ok(())
    }

    pub(super) fn ensure_distinct(&self, directories: &[&File]) -> io::Result<()> {
        for (index, directory) in directories.iter().enumerate() {
            if self
                .protected
                .iter()
                .chain(directories[..index].iter().copied())
                .any(|other| is_same_directory(directory, other).unwrap_or(true))
            {
                return Err(io::Error::other(
                    "guest mount root aliases another or protected directory",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn ensure_unchanged(&self, directories: &[&File]) -> io::Result<()> {
        self.snapshot.ensure_unchanged()?;
        for directory in directories {
            self.ensure_supported(directory)?;
        }
        self.ensure_distinct(directories)
    }
}

#[cfg(test)]
#[path = "tests/read_only_topology_tests.rs"]
mod tests;

pub(super) fn is_same_directory(one: &File, two: &File) -> io::Result<bool> {
    let one = one.metadata()?;
    let two = two.metadata()?;
    Ok(one.dev() == two.dev() && one.ino() == two.ino())
}

pub(super) fn mount_id(directory: &File) -> io::Result<u64> {
    let mut metadata = std::mem::MaybeUninit::<libc::statx>::zeroed();
    if unsafe {
        libc::statx(
            directory.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
            libc::STATX_MNT_ID,
            metadata.as_mut_ptr(),
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    let metadata = unsafe { metadata.assume_init() };
    if metadata.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(io::Error::other(
            "guest filesystem mount IDs are unavailable",
        ));
    }
    Ok(metadata.stx_mnt_id)
}
