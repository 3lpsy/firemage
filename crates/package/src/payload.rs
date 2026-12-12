use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    sync::OnceLock,
};

const FOOTER: u64 = 48;
const MAX_GUEST: u64 = 32 << 20;
const WEB_MAGIC: &[u8; 8] = b"FCWEBUI1";
const GUEST_MAGIC: &[u8; 8] = b"FCHELP01";

pub struct WebAsset {
    pub body: Bytes,
    pub etag: String,
}

pub fn web() -> Result<&'static BTreeMap<String, WebAsset>> {
    static FILES: OnceLock<Result<BTreeMap<String, WebAsset>, String>> = OnceLock::new();
    FILES
        .get_or_init(|| load_web().map_err(|error| format!("{error:#}")))
        .as_ref()
        .map_err(anyhow::Error::msg)
}

pub fn guest() -> Result<&'static [u8]> {
    static GUEST: OnceLock<Result<Vec<u8>, String>> = OnceLock::new();
    GUEST
        .get_or_init(|| load_guest().map_err(|error| format!("{error:#}")))
        .as_ref()
        .map(Vec::as_slice)
        .map_err(anyhow::Error::msg)
}

// The kernel holds this inode even after the signed updater renames its replacement into place.
fn executable() -> Result<File> {
    File::open("/proc/self/exe").context("open running Firemage release")
}

fn load_web() -> Result<BTreeMap<String, WebAsset>> {
    let mut file = executable()?;
    let end = file.metadata()?.len();
    let section = Section::read(
        &mut file,
        end,
        WEB_MAGIC,
        crate::archive::MAX_ARCHIVE as u64,
    )?;
    crate::archive::decode(
        Bytes::from(section.bytes(&mut file)?),
        env!("CARGO_PKG_VERSION"),
    )
}

fn load_guest() -> Result<Vec<u8>> {
    let mut file = executable()?;
    let end = file.metadata()?.len();
    read_guest(&mut file, end)
}

pub(crate) fn read_guest(file: &mut (impl Read + Seek), end: u64) -> Result<Vec<u8>> {
    let web = Section::read(file, end, WEB_MAGIC, crate::archive::MAX_ARCHIVE as u64)?;
    let helper = Section::read(file, web.start, GUEST_MAGIC, MAX_GUEST)?;
    helper.bytes(file)
}

struct Section {
    start: u64,
    size: usize,
    sha256: [u8; 32],
}

impl Section {
    fn read(
        file: &mut (impl Read + Seek),
        end: u64,
        magic: &[u8; 8],
        maximum: u64,
    ) -> Result<Self> {
        let footer = end
            .checked_sub(FOOTER)
            .context("truncated release footer")?;
        file.seek(SeekFrom::Start(footer))?;
        let mut actual_magic = [0; 8];
        let mut size = [0; 8];
        let mut sha256 = [0; 32];
        file.read_exact(&mut actual_magic)?;
        file.read_exact(&mut size)?;
        file.read_exact(&mut sha256)?;
        ensure!(&actual_magic == magic, "invalid Firemage release section");
        let size = u64::from_le_bytes(size);
        ensure!(
            (1..=maximum).contains(&size) && size < footer,
            "invalid Firemage release section length"
        );
        Ok(Self {
            start: footer - size,
            size: usize::try_from(size)?,
            sha256,
        })
    }

    fn bytes(&self, file: &mut (impl Read + Seek)) -> Result<Vec<u8>> {
        file.seek(SeekFrom::Start(self.start))?;
        let mut bytes = vec![0; self.size];
        file.read_exact(&mut bytes)?;
        ensure!(
            Sha256::digest(&bytes)[..] == self.sha256,
            "Firemage release section checksum mismatch"
        );
        Ok(bytes)
    }
}
