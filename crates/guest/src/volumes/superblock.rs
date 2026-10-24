use std::{fs::File, io, os::unix::fs::FileExt, path::Path};

const SUPERBLOCK_OFFSET: u64 = 1024;
const MAGIC_OFFSET: usize = 0x38;
const LABEL_OFFSET: usize = 0x78;
const LABEL_BYTES: usize = 16;

/// The ext2/3/4 volume label in a superblock read from offset 1024, if the magic matches.
pub(super) fn label(superblock: &[u8]) -> Option<&[u8]> {
    let magic = superblock.get(MAGIC_OFFSET..MAGIC_OFFSET + 2)?;
    if magic != [0x53, 0xef] {
        return None;
    }
    let label = superblock.get(LABEL_OFFSET..LABEL_OFFSET + LABEL_BYTES)?;
    let end = label.iter().position(|b| *b == 0).unwrap_or(LABEL_BYTES);
    Some(&label[..end])
}

/// Reads the label of the filesystem on `device`; `None` when it is not ext.
pub(super) fn read_label(device: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut block = [0u8; 1024];
    let read = File::open(device)?.read_at(&mut block, SUPERBLOCK_OFFSET)?;
    Ok(label(&block[..read]).map(<[u8]>::to_vec))
}
