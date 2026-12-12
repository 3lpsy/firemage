use anyhow::Context;
use std::{
    fs::File,
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::Path,
};

const ELF_HEADER: usize = 64;
const PHENT_SIZE: u64 = 56;
const MAX_PHNUM: u64 = 256;
const PT_INTERP: u32 = 3;
/// Bytes of a requested loader path read for the error message.
const MAX_INTERP: u64 = 256;

/// Refuses an executable that requests a dynamic loader (`PT_INTERP`): the jail has none.
/// Static and static-pie ELF64 little-endian builds, such as the official release, pass.
pub fn ensure_static(path: &Path) -> anyhow::Result<()> {
    let shown = path.display();
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("{shown}: cannot open"))?;
    let metadata = file.metadata()?;
    anyhow::ensure!(metadata.is_file(), "{shown} is not a regular file");
    let length = metadata.len();
    let not_elf = || anyhow::anyhow!("{shown} is not an ELF64 little-endian executable");
    let mut header = [0; ELF_HEADER];
    file.read_exact_at(&mut header, 0).map_err(|_| not_elf())?;
    let is_executable = matches!(u16_at(&header, 16), 2 | 3);
    if header[..4] != *b"\x7fELF" || header[4] != 2 || header[5] != 1 || !is_executable {
        return Err(not_elf());
    }
    let (offset, count) = (u64_at(&header, 32)?, u64::from(u16_at(&header, 56)));
    anyhow::ensure!(
        u64::from(u16_at(&header, 54)) == PHENT_SIZE && count <= MAX_PHNUM,
        "{shown} has an invalid ELF program header table"
    );
    let size = count * PHENT_SIZE;
    anyhow::ensure!(
        offset.checked_add(size).is_some_and(|end| end <= length),
        "{shown} has a truncated ELF program header table"
    );
    let mut table = vec![0; size as usize];
    file.read_exact_at(&mut table, offset)?;
    let (entries, _) = table.as_chunks::<{ PHENT_SIZE as usize }>();
    match entries
        .iter()
        .find(|entry| u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]) == PT_INTERP)
    {
        None => Ok(()),
        Some(entry) => anyhow::bail!(
            "{shown} is dynamically linked (loader {}); jailed VMs need a statically linked Firecracker such as the official release binary",
            loader(&file, length, u64_at(entry, 8)?, u64_at(entry, 32)?)
        ),
    }
}

/// The requested loader path, lossy, with control characters replaced; `unknown` past EOF.
fn loader(file: &File, length: u64, offset: u64, size: u64) -> String {
    let size = size.min(MAX_INTERP);
    if offset.checked_add(size).is_none_or(|end| end > length) {
        return "unknown".into();
    }
    let mut bytes = vec![0; size as usize];
    if file.read_exact_at(&mut bytes, offset).is_err() {
        return "unknown".into();
    }
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end])
        .chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u64_at(bytes: &[u8], at: usize) -> anyhow::Result<u64> {
    bytes
        .get(at..)
        .and_then(|tail| tail.first_chunk::<8>())
        .copied()
        .map(u64::from_le_bytes)
        .context("truncated ELF integer")
}
