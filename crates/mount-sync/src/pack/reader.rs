use super::format;
use super::index::{PackStore, private_file};
use firemage_mount_types::Digest;
use sha2::{Digest as _, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

impl PackStore {
    pub(crate) fn open_member(&self, digest: &Digest, size: u64) -> io::Result<(File, u64)> {
        let (id, member) = self
            .locations
            .get(digest)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if member.size != size {
            return Err(format::invalid());
        }
        let mut file = private_file(&self.path(*id, ".pack"))?;
        let pack = self.packs.get(id).ok_or_else(format::invalid)?;
        if file.metadata()?.len() != pack.bytes {
            return Err(format::invalid());
        }
        file.seek(SeekFrom::Start(member.offset))?;
        Ok((file, member.offset))
    }
}

pub(crate) fn verify_file(
    file: &mut File,
    offset: u64,
    size: u64,
    digest: Digest,
    context: Option<&crate::OperationContext>,
) -> io::Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    let mut reader = file.take(size);
    let mut hash = Sha256::new();
    let mut read = 0u64;
    let mut buffer = [0; 65536];
    loop {
        if let Some(context) = context {
            context.checkpoint()?;
        }
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        read += count as u64;
        hash.update(&buffer[..count]);
        if let Some(context) = context {
            context.record_recovery_verification(count as u64);
        }
    }
    if read != size {
        return Err(io::Error::other("mount recovery content size mismatch"));
    }
    if <Digest>::from(hash.finalize()) != digest {
        return Err(io::Error::other("mount recovery digest mismatch"));
    }
    Ok(())
}
