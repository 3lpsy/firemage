#![cfg(test)]
#![allow(unsafe_code)]
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{BatchEntry, BatchInput, Endpoint};
use firemage_mount_types::{Entry, EntryKind, Limits, Permissions, RelativePath};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

struct Input<'a> {
    root: &'a Path,
    payload: &'a [u8],
    reads: usize,
    prepared: bool,
}
impl BatchInput for Input<'_> {
    fn with_reader(
        &mut self,
        index: usize,
        consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
    ) -> io::Result<Entry> {
        assert_eq!(index, self.reads);
        self.reads += 1;
        let stages: Vec<_> = std::fs::read_dir(self.root)?
            .map(|row| row.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .as_encoded_bytes()
                    .starts_with(b".firemage-stage-")
            })
            .collect();
        assert_eq!(stages.len(), 1);
        assert_eq!(
            std::fs::read_dir(&stages[0])?.count(),
            if self.prepared { 32 } else { 0 }
        );
        consume(&mut &self.payload[..])
    }
}

fn fd_count() -> usize {
    std::fs::read_dir("/proc/self/fd").unwrap().count()
}

// This executable has one test because descriptor limits affect the entire process.
#[test]
fn max_batch_and_pressure_fallback_fit_the_worker_descriptor_limit() {
    let limit = libc::rlimit {
        rlim_cur: 128,
        rlim_max: 128,
    };
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
    let payload = vec![42; 1024 * 1024 / 32];
    let entries: Vec<_> = (0..32)
        .map(|index| BatchEntry {
            path: RelativePath::new(format!("file-{index:02}").as_bytes()).unwrap(),
            desired: Entry {
                kind: EntryKind::File {
                    size: payload.len() as u64,
                    digest: Sha256::digest(&payload).into(),
                },
                mode: 0o644,
                modified_ns: None,
                xattrs: Default::default(),
                hardlink: None,
            },
        })
        .collect();
    for pressure in [false, true] {
        let before = fd_count();
        let root = tempfile::tempdir().unwrap();
        let mut endpoint =
            FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default())
                .unwrap();
        let mut occupied = Vec::new();
        if pressure {
            loop {
                match File::open("/dev/null") {
                    Ok(file) => occupied.push(file),
                    Err(error) => {
                        assert_eq!(error.raw_os_error(), Some(libc::EMFILE));
                        break;
                    }
                }
            }
            for _ in 0..12 {
                occupied.pop();
            }
        } else {
            for _ in 0..64 {
                occupied.push(File::open("/dev/null").unwrap());
            }
        }
        let mut input = Input {
            root: root.path(),
            payload: &payload,
            reads: 0,
            prepared: !pressure,
        };
        let outcome = endpoint.apply_batch(&entries, &mut input).unwrap();
        assert_eq!(outcome.entries.len(), 32);
        assert_eq!(outcome.parent_flushes, Some(1));
        assert_eq!(input.reads, 32);
        drop(occupied);
        for entry in &entries {
            assert_eq!(
                std::fs::read(
                    root.path()
                        .join(std::str::from_utf8(entry.path.as_bytes()).unwrap())
                )
                .unwrap(),
                payload
            );
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 32);
        drop(endpoint);
        assert_eq!(fd_count(), before);
    }
}
