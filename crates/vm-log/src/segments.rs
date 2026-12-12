use firemage_wire_vm_log::VmLogRecord;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const EXTENSION: &str = "jsonl";

/// One file of consecutive records, named after the first record's sequence number.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment {
    pub(crate) first: u64,
    pub(crate) bytes: u64,
}

/// The size limits rotation enforces.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) cap: u64,
    pub(crate) segment: u64,
}

/// One VM's segments. Loaded from disk on first use; `is_purged` refuses writes after delete.
pub(crate) struct VmLog {
    dir: PathBuf,
    loaded: bool,
    pub(crate) is_purged: bool,
    segments: Vec<Segment>,
    next_seq: u64,
    file: Option<File>,
}

pub(crate) fn segment_path(dir: &Path, first: u64) -> PathBuf {
    dir.join(format!("{first:020}.{EXTENSION}"))
}

impl VmLog {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            loaded: false,
            is_purged: false,
            segments: Vec::new(),
            next_seq: 1,
            file: None,
        }
    }

    pub(crate) fn bytes(&mut self) -> io::Result<u64> {
        self.ensure_loaded()?;
        Ok(self.segments.iter().map(|segment| segment.bytes).sum())
    }

    /// Paths and first sequence numbers, oldest first, for a reader that runs unlocked.
    pub(crate) fn snapshot(&mut self) -> io::Result<Vec<(u64, PathBuf)>> {
        self.ensure_loaded()?;
        Ok(self
            .segments
            .iter()
            .map(|segment| (segment.first, segment_path(&self.dir, segment.first)))
            .collect())
    }

    /// Stores `record` under the next sequence number, rotating first so the VM stays under
    /// the cap. Returns the record as stored.
    pub(crate) fn append(
        &mut self,
        mut record: VmLogRecord,
        limits: Limits,
    ) -> io::Result<VmLogRecord> {
        self.ensure_loaded()?;
        record.seq = self.next_seq;
        let mut line = serde_json::to_vec(&record).map_err(io::Error::other)?;
        line.push(b'\n');
        let length = line.len() as u64;
        let is_full = self
            .segments
            .last()
            .is_none_or(|last| last.bytes > 0 && last.bytes + length > limits.segment);
        if is_full {
            self.segments.push(Segment {
                first: record.seq,
                bytes: 0,
            });
            self.file = None;
        }
        while self.segments.len() > 1 && self.total() + length > limits.cap {
            let oldest = self.segments.remove(0);
            remove_if_present(&segment_path(&self.dir, oldest.first))?;
        }
        let file = match &mut self.file {
            Some(file) => file,
            None => self.file.insert(self.open_last()?),
        };
        file.write_all(&line)?;
        if let Some(last) = self.segments.last_mut() {
            last.bytes += length;
        }
        self.next_seq += 1;
        Ok(record)
    }

    /// Removes every segment and returns the bytes freed. Sequence numbers keep counting, so
    /// a follower's cursor stays valid.
    pub(crate) fn clear(&mut self) -> io::Result<u64> {
        self.ensure_loaded()?;
        let bytes = self.total();
        self.file = None;
        for segment in self.segments.drain(..) {
            remove_if_present(&segment_path(&self.dir, segment.first))?;
        }
        Ok(bytes)
    }

    fn total(&self) -> u64 {
        self.segments.iter().map(|segment| segment.bytes).sum()
    }

    fn open_last(&self) -> io::Result<File> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let first = self
            .segments
            .last()
            .map_or(self.next_seq, |last| last.first);
        OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(segment_path(&self.dir, first))
    }

    /// Lists the segments and resumes the sequence after the last complete record; a torn
    /// final line from a crash is cut so the next append starts on a fresh line.
    fn ensure_loaded(&mut self) -> io::Result<()> {
        if self.loaded {
            return Ok(());
        }
        let mut segments = Vec::new();
        match fs::read_dir(&self.dir) {
            Ok(entries) => {
                for entry in entries {
                    let path = entry?.path();
                    let first = path
                        .extension()
                        .filter(|extension| *extension == EXTENSION)
                        .and(path.file_stem())
                        .and_then(|stem| stem.to_str())
                        .and_then(|stem| stem.parse::<u64>().ok());
                    if let Some(first) = first {
                        let bytes = fs::symlink_metadata(&path)?.len();
                        segments.push(Segment { first, bytes });
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        segments.sort_by_key(|segment| segment.first);
        let mut next_seq = segments.last().map_or(1, |last| last.first);
        if let Some(last) = segments.last_mut() {
            let path = segment_path(&self.dir, last.first);
            let bytes = fs::read(&path)?;
            let complete = bytes
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |at| at + 1);
            if complete < bytes.len() {
                OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(&path)?
                    .set_len(complete as u64)?;
                last.bytes = complete as u64;
            }
            let last_seq = bytes[..complete]
                .split(|byte| *byte == b'\n')
                .rev()
                .find_map(|line| serde_json::from_slice::<VmLogRecord>(line).ok())
                .map(|record| record.seq);
            if let Some(seq) = last_seq {
                next_seq = next_seq.max(seq + 1);
            }
        }
        self.segments = segments;
        self.next_seq = next_seq;
        self.loaded = true;
        Ok(())
    }
}

pub(crate) fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
