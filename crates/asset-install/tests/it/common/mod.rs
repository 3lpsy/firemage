#![allow(unsafe_code)]
use firemage_asset_install::*;
use std::{fs, io::Cursor, path::Path};

pub struct Fixture {
    pub guest: tempfile::TempDir,
    pub seed: tempfile::TempDir,
}
impl Fixture {
    pub fn new() -> Self {
        Self {
            guest: tempfile::tempdir().unwrap(),
            seed: tempfile::tempdir().unwrap(),
        }
    }
    pub fn entry(&self, kind: AssetInstallKind) -> AssetInstallEntry {
        AssetInstallEntry {
            attachment_id: "00000000-0000-0000-0000-000000000001".into(),
            asset_id: "00000000-0000-0000-0000-000000000002".into(),
            source: "input".into(),
            destination: "/workspace/project".into(),
            kind,
            install: AssetInstallPolicy::EveryStart,
            directory_mode: AssetDirectoryMode::Replace,
            uid: unsafe { libc::geteuid() },
            gid: unsafe { libc::getegid() },
            mode: 0o644,
        }
    }
    pub fn install(&self, entries: Vec<AssetInstallEntry>) -> anyhow::Result<()> {
        install(
            &AssetInstallManifest {
                version: 1,
                maximum_bytes: 1024 * 1024,
                entries,
            },
            self.seed.path(),
            self.guest.path(),
        )
    }
    pub fn archive(&self, files: &[(&str, &[u8], u32)], links: &[(&str, &str)]) {
        archive(&self.seed.path().join("input"), files, links);
    }
}

pub fn archive(path: &Path, files: &[(&str, &[u8], u32)], links: &[(&str, &str)]) {
    let mut builder = tar::Builder::new(fs::File::create(path).unwrap());
    for (path, bytes, mode) in
        std::iter::once(&(".git/HEAD", b"ref: refs/heads/main\n".as_slice(), 0o644))
            .chain(files.iter())
    {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(*mode);
        header.set_cksum();
        builder
            .append_data(&mut header, path, Cursor::new(bytes))
            .unwrap();
    }
    for (path, target) in links {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        builder.append_link(&mut header, path, target).unwrap();
    }
    builder.finish().unwrap();
}
