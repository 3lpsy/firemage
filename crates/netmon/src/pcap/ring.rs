//! Two-half pcap ring: the active file rotates over `<path>.1` at half the cap.
use super::writer::{GLOBAL_HEADER_LEN, global_header, record_len, write_record};
use crate::{
    limits::{PCAP_SNAPLEN_FULL, PCAP_SNAPLEN_TRUNCATED, READ_BUFFER},
    session::PcapConfig,
};
use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

const BUFFER: usize = 64 * 1024;

pub struct Ring {
    active: PathBuf,
    previous: PathBuf,
    half: u64,
    snaplen: u32,
    file: BufWriter<File>,
    active_bytes: u64,
    previous_bytes: u64,
}

/// `<active>.1`, the older half of the ring.
pub fn previous_path(active: &Path) -> PathBuf {
    let mut name = active.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

impl Ring {
    /// An existing active file is kept as the previous half so a restart loses nothing.
    pub fn open(config: &PcapConfig) -> io::Result<Self> {
        let snaplen = if config.full_payload {
            PCAP_SNAPLEN_FULL
        } else {
            PCAP_SNAPLEN_TRUNCATED
        };
        let half = config.max_bytes / 2;
        let min_half = GLOBAL_HEADER_LEN as u64 + record_len(READ_BUFFER, snaplen);
        if half < min_half {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("pcap cap must be at least {} bytes", min_half * 2),
            ));
        }
        let active = config.path.clone();
        let previous = previous_path(&active);
        if fs::metadata(&active)
            .map(|m| m.len() > GLOBAL_HEADER_LEN as u64)
            .unwrap_or(false)
        {
            fs::rename(&active, &previous)?;
        }
        let previous_bytes = fs::metadata(&previous).map(|m| m.len()).unwrap_or(0);
        let file = start_file(&active, snaplen)?;
        Ok(Self {
            active,
            previous,
            half,
            snaplen,
            file,
            active_bytes: GLOBAL_HEADER_LEN as u64,
            previous_bytes,
        })
    }

    pub fn write(&mut self, ts_us: i64, frame: &[u8], wire_len: u32) -> io::Result<()> {
        let len = record_len(frame.len(), self.snaplen);
        if self.active_bytes + len > self.half && self.active_bytes > GLOBAL_HEADER_LEN as u64 {
            self.rotate()?;
        }
        let written = write_record(&mut self.file, ts_us, self.snaplen, frame, wire_len)?;
        self.active_bytes += written as u64;
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        fs::rename(&self.active, &self.previous)?;
        self.previous_bytes = self.active_bytes;
        self.file = start_file(&self.active, self.snaplen)?;
        self.active_bytes = GLOBAL_HEADER_LEN as u64;
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }

    /// Bytes across both halves, as written (buffered bytes included).
    pub fn bytes(&self) -> u64 {
        self.active_bytes + self.previous_bytes
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        let _ = self.file.flush();
    }
}

fn start_file(path: &Path, snaplen: u32) -> io::Result<BufWriter<File>> {
    let mut file = BufWriter::with_capacity(BUFFER, File::create(path)?);
    file.write_all(&global_header(snaplen))?;
    // The header lands on disk at once so the file is always a valid pcap.
    file.flush()?;
    Ok(file)
}
