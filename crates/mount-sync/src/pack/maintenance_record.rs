use super::format::{self, PackId};
use super::index::private_file;
use firemage_mount_types::Digest;
use sha2::{Digest as _, Sha256};
use std::io::{self, Read};
use std::path::Path;

pub(super) const RECORD_NAME: &str = "_pack-maintenance";
pub(super) const RECORD_MAX: u64 = 16 * 1024;
const MAGIC: &[u8; 8] = b"FMPMOVE1";

pub(super) struct Record {
    pub id: PackId,
    pub checksum: Digest,
    pub members: Vec<(Digest, u64)>,
}

impl Record {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(96 + self.members.len() * 40);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(self.members.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&self.id);
        bytes.extend_from_slice(&self.checksum);
        for (digest, size) in &self.members {
            bytes.extend_from_slice(digest);
            bytes.extend_from_slice(&size.to_le_bytes());
        }
        let checksum = Sha256::digest(&bytes);
        bytes.extend_from_slice(&checksum);
        bytes
    }

    pub fn read(path: &Path) -> io::Result<Option<Self>> {
        let mut file = match private_file(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let size = file.metadata()?.len();
        if !(96..=96 + format::MAX_MEMBERS as u64 * 40).contains(&size) {
            return Err(format::invalid());
        }
        let mut bytes = Vec::with_capacity(size as usize);
        file.by_ref().take(RECORD_MAX + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != size || &bytes[..8] != MAGIC || bytes[8..12] != 1u32.to_le_bytes()
        {
            return Err(format::invalid());
        }
        let count = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        if count > format::MAX_MEMBERS || bytes.len() != 96 + count * 40 {
            return Err(format::invalid());
        }
        let checksum: Digest = Sha256::digest(&bytes[..bytes.len() - 32]).into();
        if checksum != bytes[bytes.len() - 32..] {
            return Err(format::invalid());
        }
        let mut members = Vec::with_capacity(count);
        for row in bytes[64..bytes.len() - 32].as_chunks::<40>().0 {
            let digest: Digest = row[..32].try_into().unwrap();
            let size = u64::from_le_bytes(row[32..].try_into().unwrap());
            if !(1..=format::MAX_SMALL).contains(&size)
                || members.last().is_some_and(|(last, _)| last >= &digest)
            {
                return Err(format::invalid());
            }
            members.push((digest, size));
        }
        Ok(Some(Self {
            id: bytes[16..32].try_into().unwrap(),
            checksum: bytes[32..64].try_into().unwrap(),
            members,
        }))
    }
}
