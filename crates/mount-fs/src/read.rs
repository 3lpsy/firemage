use crate::{FilesystemEndpoint, sys};
use firemage_mount_sync::changed;
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsRawFd,
};

impl FilesystemEndpoint {
    pub(crate) fn read_entry(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.filters.ensure_selected(path)?;
        self.ensure_expected(path, Some(expected))?;
        #[cfg(feature = "benchmark-faults")]
        firemage_mount_sync::benchmark::checkpoint("scan-read-replace", Some(path.as_bytes()));
        let EntryKind::File { size, digest } = expected.kind else {
            return Err(io::Error::other("only regular files have byte contents"));
        };
        let mut file = File::from(
            sys::open_beneath(
                self.root.as_raw_fd(),
                path.as_bytes(),
                libc::O_RDONLY | libc::O_NONBLOCK,
            )
            .map_err(crate::races::observed)?,
        );
        let before = sys::stat(file.as_raw_fd())?;
        if before.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(changed("special file replaced an observed regular file"));
        }
        self.ensure_links(&before)?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut buffer = [0; 65536];
        loop {
            if let Some(operation) = &self.operation {
                operation.checkpoint()?;
            }
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            total = total
                .checked_add(n as u64)
                .ok_or_else(|| io::Error::other("file size overflow"))?;
            if total > size {
                return Err(changed("file changed while reading"));
            }
            hasher.update(&buffer[..n]);
            output.write_all(&buffer[..n])?;
        }
        let actual: [u8; 32] = hasher.finalize().into();
        if total != size
            || actual != digest
            || !sys::is_same(&before, &sys::stat(file.as_raw_fd())?)
        {
            return Err(changed("file changed while reading"));
        }
        self.ensure_expected(path, Some(expected))
    }
}
