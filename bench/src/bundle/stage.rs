use super::manifest::{bundle_manifest, inventory};
use crate::control::{MARKER, remove_owned, scratch_dir};
use crate::error::{Failure, Outcome};
use crate::jsonio::encoded;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A private, verified copy of the bundle; the source can change afterwards without effect.
pub struct Staged {
    pub root: PathBuf,
    pub bundle: PathBuf,
    parent: PathBuf,
}

fn copy_verified(source: &Path, destination: &Path, size: u64, sha256: &str) -> Outcome<()> {
    let mut incoming = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)?;
    let metadata = incoming.metadata()?;
    if !metadata.is_file() || metadata.len() != size {
        return Err(Failure::failed(format!(
            "changed benchmark artifact: {}",
            source.display()
        )));
    }
    let mut outgoing = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let (mut checksum, mut remaining, mut block) = (Sha256::new(), size, vec![0u8; 1 << 20]);
    while remaining > 0 {
        let read = incoming.read(&mut block[..remaining.min(1 << 20) as usize])?;
        if read == 0 {
            return Err(Failure::failed(format!(
                "short benchmark artifact: {}",
                source.display()
            )));
        }
        outgoing.write_all(&block[..read])?;
        checksum.update(&block[..read]);
        remaining -= read as u64;
    }
    if incoming.read(&mut [0u8; 1])? != 0 || hex::encode(checksum.finalize()) != sha256 {
        return Err(Failure::failed(format!(
            "changed benchmark artifact: {}",
            source.display()
        )));
    }
    Ok(())
}

impl Staged {
    /// Copies every verified file into `<parent>/fm-bench-bundle-*/bundle` and re-verifies the copy.
    pub fn create(source: &Path, manifest: &Value, parent: &Path) -> Outcome<Self> {
        if &bundle_manifest(source)? != manifest {
            return Err(Failure::failed(
                "source benchmark manifest changed after verification",
            ));
        }
        let root = scratch_dir(parent, "fm-bench-bundle-")?;
        fs::write(root.join(MARKER), "firemage-mount-bench-v1\n")?;
        let staged = Self {
            bundle: root.join("bundle"),
            root,
            parent: parent.to_path_buf(),
        };
        let populated = (|| -> Outcome<()> {
            fs::create_dir(&staged.bundle)?;
            fs::set_permissions(&staged.bundle, fs::Permissions::from_mode(0o755))?;
            for name in inventory(manifest) {
                let record = &manifest["files"][&name];
                let destination = staged.bundle.join(&name);
                copy_verified(
                    &source.join(&name),
                    &destination,
                    record["size"].as_u64().unwrap_or_default(),
                    record["sha256"].as_str().unwrap_or_default(),
                )?;
                fs::set_permissions(&destination, fs::Permissions::from_mode(0o555))?;
            }
            // Serialize the captured, verified manifest instead of trusting a second source read.
            let path = staged.bundle.join("benchmark.json");
            fs::write(&path, [encoded(manifest), b"\n".to_vec()].concat())?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444))?;
            if &bundle_manifest(&staged.bundle)? != manifest {
                return Err(Failure::failed("staged benchmark manifest changed"));
            }
            Ok(())
        })();
        match populated {
            Ok(()) => Ok(staged),
            Err(error) => {
                let _ = staged.remove();
                Err(error)
            }
        }
    }

    pub fn remove(&self) -> Outcome<()> {
        remove_owned(&self.root, &self.parent)
    }
}
