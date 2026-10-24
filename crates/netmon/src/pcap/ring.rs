//! Two-half pcap ring: the active file rotates over `<path>.1` at half the cap.
use super::writer::{GLOBAL_HEADER_LEN, global_header, record_len, write_record};
use crate::{
    limits::{PCAP_SNAPLEN_FULL, PCAP_SNAPLEN_TRUNCATED, read_buffer},
    session::PcapConfig,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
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
    /// Resume compatible history, removing only an incomplete final record left by interruption.
    pub fn open(config: &PcapConfig) -> io::Result<Self> {
        let snaplen = if config.full_payload {
            PCAP_SNAPLEN_FULL
        } else {
            PCAP_SNAPLEN_TRUNCATED
        };
        let half = config.max_bytes / 2;
        let min_half =
            GLOBAL_HEADER_LEN as u64 + record_len(read_buffer(config.full_payload), snaplen);
        if half < min_half {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("pcap cap must be at least {} bytes", min_half * 2),
            ));
        }
        let active = config.path.clone();
        let previous = previous_path(&active);
        let previous_bytes = match fs::metadata(&previous) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error),
        };
        let (file, active_bytes) = match OpenOptions::new().read(true).append(true).open(&active) {
            Ok(mut file) => {
                let bytes = validate_active(&mut file, snaplen)?;
                (BufWriter::with_capacity(BUFFER, file), bytes)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                (start_file(&active, snaplen)?, GLOBAL_HEADER_LEN as u64)
            }
            Err(error) => return Err(error),
        };
        Ok(Self {
            active,
            previous,
            half,
            snaplen,
            file,
            active_bytes,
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

/// Validate before append; retain complete records and reject malformed history without mutation.
fn validate_active(file: &mut File, snaplen: u32) -> io::Result<u64> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "pcap history is incompatible or invalid; retained files remain available",
        )
    };
    let bytes = file.metadata()?.len();
    let mut reader = BufReader::with_capacity(BUFFER, &mut *file);
    let mut header = [0; GLOBAL_HEADER_LEN];
    reader.read_exact(&mut header).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            invalid()
        } else {
            error
        }
    })?;
    if header != global_header(snaplen) {
        return Err(invalid());
    }
    let mut position = GLOBAL_HEADER_LEN as u64;
    while position < bytes {
        if bytes - position < super::writer::RECORD_HEADER_LEN as u64 {
            break;
        }
        let mut record = [0; super::writer::RECORD_HEADER_LEN];
        reader.read_exact(&mut record)?;
        let micros = u32::from_le_bytes(record[4..8].try_into().expect("timestamp"));
        let included = u32::from_le_bytes(record[8..12].try_into().expect("included length"));
        let original = u32::from_le_bytes(record[12..16].try_into().expect("original length"));
        if included > snaplen || included > original || micros >= 1_000_000 {
            return Err(invalid());
        }
        let end = position + record.len() as u64 + u64::from(included);
        if end > bytes {
            break;
        }
        reader.seek_relative(i64::from(included))?;
        position = end;
    }
    drop(reader);
    if position < bytes {
        // A killed buffered writer can leave a header or payload fragment after the valid prefix.
        file.set_len(position)?;
    }
    Ok(position)
}
