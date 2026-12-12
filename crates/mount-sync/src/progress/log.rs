use super::{
    group::{Cursor, Groups},
    storage::ensure_private,
    types::{ActivePlan, Event},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub(super) const HEADER_BYTES: usize = 44;

pub(super) fn encode(event: &Event) -> io::Result<Vec<u8>> {
    let mut record = Vec::with_capacity(128);
    record.resize(HEADER_BYTES, 0);
    serde_json::to_writer(&mut record, event).map_err(io::Error::other)?;
    Ok(record)
}

pub(super) fn load(
    path: &Path,
    cap: u64,
    frame: usize,
    plan: &ActivePlan,
    groups: &Groups,
) -> io::Result<(Vec<Event>, u64, Cursor)> {
    let mut file = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(0x20000)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Vec::new(), 0, Cursor::default()));
        }
        Err(error) => return Err(error),
    };
    ensure_private(&file, cap)?;
    let mut events = Vec::new();
    let mut offset = 0u64;
    let mut cursor = Cursor::default();
    loop {
        let mut header = [0; 44];
        let mut read = 0;
        while read < header.len() {
            let count = file.read(&mut header[read..])?;
            if count == 0 {
                break;
            }
            read += count;
        }
        if read == 0 {
            break;
        }
        if read != header.len() {
            truncate(&file, offset)?;
            break;
        }
        let length = u32::from_be_bytes(header[..4].try_into().map_err(io::Error::other)?) as usize;
        let sequence = u64::from_be_bytes(header[4..12].try_into().map_err(io::Error::other)?);
        if length == 0
            || length > frame
            || sequence != events.len() as u64 + 1
            || offset.saturating_add(44 + length as u64) > cap
        {
            return Err(io::Error::other("invalid mount progress record header"));
        }
        let mut data = vec![0; length];
        match file.read_exact(&mut data) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                truncate(&file, offset)?;
                break;
            }
            Err(error) => return Err(error),
        }
        let mut hasher = Sha256::new();
        hasher.update(sequence.to_be_bytes());
        hasher.update(&data);
        if hasher.finalize().as_slice() != &header[12..] {
            return Err(io::Error::other("mount progress record checksum mismatch"));
        }
        let event = serde_json::from_slice(&data).map_err(io::Error::other)?;
        cursor.accept(&event, 44 + length, plan, groups)?;
        events.push(event);
        offset += 44 + length as u64;
    }
    Ok((events, offset, cursor))
}
pub(super) fn append(
    file: &mut File,
    sequence: u64,
    record: &mut [u8],
    used: u64,
    cap: u64,
    frame: usize,
) -> io::Result<u64> {
    let length = record
        .len()
        .checked_sub(HEADER_BYTES)
        .ok_or_else(|| io::Error::other("invalid mount progress record header"))?;
    let next = used
        .checked_add(44 + length as u64)
        .filter(|size| *size <= cap)
        .ok_or_else(|| io::Error::other("mount progress log exceeds limit"))?;
    if length == 0 || length > frame {
        return Err(io::Error::other(
            "mount progress record exceeds frame limit",
        ));
    }
    if ensure_private(file, cap)?.len() != used {
        return Err(io::Error::other("mount progress log changed"));
    }
    let mut hasher = Sha256::new();
    hasher.update(sequence.to_be_bytes());
    hasher.update(&record[HEADER_BYTES..]);
    record[..4].copy_from_slice(&(length as u32).to_be_bytes());
    record[4..12].copy_from_slice(&sequence.to_be_bytes());
    record[12..HEADER_BYTES].copy_from_slice(&hasher.finalize());
    file.write_all(record)?;
    Ok(next)
}
pub(super) fn open(path: &Path, cap: u64) -> io::Result<File> {
    let file = match OpenOptions::new()
        .append(true)
        .custom_flags(0x20000)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // A published plan can precede log creation; no intent or effect existed yet.
            let file = OpenOptions::new()
                .append(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(0x20000)
                .open(path)?;
            file.sync_all()?;
            File::open(
                path.parent()
                    .ok_or_else(|| io::Error::other("missing log parent"))?,
            )?
            .sync_all()?;
            file
        }
        Err(error) => return Err(error),
    };
    ensure_private(&file, cap)?;
    Ok(file)
}
fn truncate(file: &File, length: u64) -> io::Result<()> {
    file.set_len(length)?;
    file.sync_all()
}
