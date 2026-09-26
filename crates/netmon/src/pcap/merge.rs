//! Streams both ring halves as one pcap file.
use super::{
    ring::previous_path,
    writer::{GLOBAL_HEADER_LEN, global_header},
};
use crate::limits::PCAP_SNAPLEN_FULL;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

pub struct MergedPcap {
    inner: Box<dyn Read + Send>,
}

impl MergedPcap {
    /// One global header, then the records of `<active>.1` (if any), then the active records.
    pub fn open(active: &Path) -> io::Result<Self> {
        let active_file = File::open(active)?;
        let previous = File::open(previous_path(active)).ok();
        let header = read_header(&active_file)?
            .or_else(|| {
                previous
                    .as_ref()
                    .and_then(|f| read_header(f).ok().flatten())
            })
            .unwrap_or_else(|| global_header(PCAP_SNAPLEN_FULL));
        let mut inner: Box<dyn Read + Send> = Box::new(io::Cursor::new(header.to_vec()));
        if let Some(previous) = previous {
            inner = Box::new(inner.chain(body(previous)?));
        }
        inner = Box::new(inner.chain(body(active_file)?));
        Ok(Self { inner })
    }
}

impl Read for MergedPcap {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

/// Bytes on disk across both halves.
pub fn on_disk_bytes(active: &Path) -> u64 {
    let size = |p: &Path| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    size(active) + size(&previous_path(active))
}

fn read_header(mut file: &File) -> io::Result<Option<[u8; GLOBAL_HEADER_LEN]>> {
    let mut header = [0u8; GLOBAL_HEADER_LEN];
    file.seek(SeekFrom::Start(0))?;
    match file.read_exact(&mut header) {
        Ok(()) => Ok(Some(header)),
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(err) => Err(err),
    }
}

/// The records of one half: everything after its own header (empty when it has none).
fn body(mut file: File) -> io::Result<File> {
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.min(GLOBAL_HEADER_LEN as u64)))?;
    Ok(file)
}
