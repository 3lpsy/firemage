use firemage_mount_types::Digest;
use sha2::{Digest as _, Sha256};
use std::io::{self, Read, Seek, SeekFrom};

pub(super) const MAGIC: &[u8; 8] = b"FMPACK01";
pub(super) const FOOTER_MAGIC: &[u8; 8] = b"FMPIDX01";
pub(super) const HEADER: u64 = 32;
pub(super) const FOOTER: u64 = 64;
pub(super) const INDEX_ENTRY: u64 = 48;
pub(super) const MAX_MEMBERS: usize = 128;
pub(crate) const MAX_SMALL: u64 = 64 * 1024;
pub(crate) const MAX_PAYLOAD: u64 = 8 * 1024 * 1024;
pub(crate) const MAX_PACK_BYTES: u64 = MAX_PAYLOAD + 128 * INDEX_ENTRY + HEADER + FOOTER;
pub(crate) type PackId = [u8; 16];

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Member {
    pub digest: Digest,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone)]
pub(super) struct Pack {
    pub members: Vec<Member>,
    pub bytes: u64,
    pub checksum: Digest,
}

pub(super) fn field<const N: usize>(bytes: &[u8], offset: usize) -> io::Result<[u8; N]> {
    bytes
        .get(offset..)
        .and_then(<[u8]>::first_chunk::<N>)
        .copied()
        .ok_or_else(invalid)
}

pub(super) fn invalid() -> io::Error {
    io::Error::other("invalid mount recovery pack")
}

pub(super) fn header(id: PackId) -> [u8; 32] {
    let mut header = [0; 32];
    header[..8].copy_from_slice(MAGIC);
    header[8..12].copy_from_slice(&1u32.to_le_bytes());
    header[16..].copy_from_slice(&id);
    header
}

pub(super) fn trailer(id: PackId, members: &[Member], payload: u64) -> Vec<u8> {
    let mut index = Vec::with_capacity(members.len() * 48 + 64);
    for member in members {
        index.extend_from_slice(&member.digest);
        index.extend_from_slice(&member.offset.to_le_bytes());
        index.extend_from_slice(&member.size.to_le_bytes());
    }
    let index_len = index.len() as u64;
    index.extend_from_slice(FOOTER_MAGIC);
    index.extend_from_slice(&1u32.to_le_bytes());
    index.extend_from_slice(&(members.len() as u32).to_le_bytes());
    index.extend_from_slice(&payload.to_le_bytes());
    index.extend_from_slice(&index_len.to_le_bytes());
    let mut hash = Sha256::new();
    hash.update(header(id));
    hash.update(&index);
    index.extend_from_slice(&hash.finalize());
    index
}

pub(super) fn read(file: &mut std::fs::File, id: PackId) -> io::Result<Pack> {
    let bytes = file.metadata()?.len();
    if !(HEADER + FOOTER + INDEX_ENTRY + 1..=MAX_PACK_BYTES).contains(&bytes) {
        return Err(invalid());
    }
    let mut actual_header = [0; 32];
    file.read_exact(&mut actual_header)?;
    if actual_header != header(id) {
        return Err(invalid());
    }
    file.seek(SeekFrom::End(-(FOOTER as i64)))?;
    let mut footer = [0; 64];
    file.read_exact(&mut footer)?;
    let count = u32::from_le_bytes(field(&footer, 12)?) as usize;
    let payload = u64::from_le_bytes(field(&footer, 16)?);
    let index_len = u64::from_le_bytes(field(&footer, 24)?);
    if &footer[..8] != FOOTER_MAGIC
        || footer[8..12] != 1u32.to_le_bytes()
        || !(1..=MAX_MEMBERS).contains(&count)
        || !(1..=MAX_PAYLOAD).contains(&payload)
        || index_len != count as u64 * INDEX_ENTRY
        || bytes != HEADER + payload + index_len + FOOTER
    {
        return Err(invalid());
    }
    file.seek(SeekFrom::Start(HEADER + payload))?;
    let mut index = vec![0; index_len as usize];
    file.read_exact(&mut index)?;
    let mut hash = Sha256::new();
    hash.update(actual_header);
    hash.update(&index);
    hash.update(&footer[..32]);
    let checksum: Digest = hash.finalize().into();
    if checksum != footer[32..] {
        return Err(invalid());
    }
    let mut members = Vec::with_capacity(count);
    for entry in index.as_chunks::<48>().0 {
        let member = Member {
            digest: field(entry, 0)?,
            offset: u64::from_le_bytes(field(entry, 32)?),
            size: u64::from_le_bytes(field(entry, 40)?),
        };
        if !(1..=MAX_SMALL).contains(&member.size)
            || member.offset < HEADER
            || member
                .offset
                .checked_add(member.size)
                .is_none_or(|end| end > HEADER + payload)
            || members
                .last()
                .is_some_and(|last: &Member| last.digest >= member.digest)
        {
            return Err(invalid());
        }
        members.push(member);
    }
    let mut ranges: Vec<_> = members
        .iter()
        .map(|member| (member.offset, member.size))
        .collect();
    ranges.sort_unstable();
    let mut end = HEADER;
    for (offset, size) in ranges {
        if offset != end {
            return Err(invalid());
        }
        end += size;
    }
    if end != HEADER + payload {
        return Err(invalid());
    }
    Ok(Pack {
        members,
        bytes,
        checksum,
    })
}
