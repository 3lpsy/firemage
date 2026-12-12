//! Pinned HTTPS downloads: curl fetches, the digest decides.

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path, process::Command, time::Duration};

/// An upstream file named by URL and SHA-256.
#[derive(Debug, Clone, Copy)]
pub struct Pinned {
    pub url: &'static str,
    pub sha256: &'static str,
}

/// Downloads `pinned` to `destination` and refuses it unless its digest matches.
pub fn fetch_pinned(pinned: Pinned, destination: &Path) -> anyhow::Result<()> {
    if !pinned.url.starts_with("https://") || pinned.sha256.len() != 64 {
        bail!("pinned downloads need an HTTPS URL and a SHA-256");
    }
    let mut command = Command::new("curl");
    command
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--proto", "=https", "--proto-redir", "=https"])
        .args(["--connect-timeout", "30", "--max-time", "600"])
        .args(["--retry", "3", "--retry-all-errors", "--output"])
        .arg(destination)
        .arg(pinned.url);
    crate::process::checked(&mut command, Duration::from_secs(1900))?;
    let actual = sha256_file(destination)?;
    if actual != pinned.sha256 {
        let _ = std::fs::remove_file(destination);
        bail!(
            "{} has SHA-256 {actual}, expected {}",
            pinned.url,
            pinned.sha256
        );
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> anyhow::Result<String> {
    let mut file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hex(&hash.finalize()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
