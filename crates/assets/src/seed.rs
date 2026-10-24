use anyhow::Context;
use firemage_asset_install::{FILE_MANIFEST_PATH, FileInstallEntry, FileInstallManifest};
use firemage_wire::BootFile;
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// Public egress CA that non-root guest users read through `SSL_CERT_FILE` and peers.
const PUBLIC_CA: &str = "firemage/ca.pem";
/// Optional script that adds the egress CA to the guest system trust store.
const TRUST_SCRIPT: &str = "firemage/trust-ca.sh";
/// Volume list the helper mounts before anything else.
const VOLUMES: &str = "firemage/volumes.json";
const ASSETS: &str = "firemage/assets.json";

// The seed is a guest disk; no directory from the host is mounted in a VM.
pub async fn seed(
    files: &[BootFile],
    userdata: Option<&str>,
    directory: &Path,
    maximum: u64,
) -> anyhow::Result<Option<PathBuf>> {
    let staging = directory.join("seed");
    match tokio::fs::symlink_metadata(&staging).await {
        Ok(meta) if meta.is_dir() => tokio::fs::remove_dir_all(&staging).await?,
        Ok(_) => tokio::fs::remove_file(&staging).await?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let disk = directory.join("seed.ext4");
    if files.is_empty() && userdata.is_none() {
        match tokio::fs::remove_file(&disk).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        return Ok(None);
    }
    let result = async {
        let bytes = stage(files, userdata, &staging, maximum).await?;
        let size_mib = 64.max(bytes.div_ceil(1024 * 1024) * 5 / 4 + 16);
        crate::ext4(&staging, &disk, size_mib, "firemage-seed").await?;
        crate::seed_owner::ensure_root_owned(&staging, &disk).await?;
        tokio::fs::set_permissions(&disk, std::fs::Permissions::from_mode(0o600)).await?;
        anyhow::Ok(())
    }
    .await;
    if staging.exists() {
        tokio::fs::remove_dir_all(&staging).await?;
    }
    if result.is_err() {
        let _ = tokio::fs::remove_file(&disk).await;
    }
    result?;
    Ok(Some(disk))
}
async fn stage(
    files: &[BootFile],
    userdata: Option<&str>,
    staging: &Path,
    maximum: u64,
) -> anyhow::Result<u64> {
    let copies = FileInstallManifest {
        version: firemage_asset_install::MANIFEST_VERSION,
        maximum_bytes: maximum,
        entries: files
            .iter()
            .filter_map(|file| {
                file.destination
                    .as_ref()
                    .map(|destination| FileInstallEntry {
                        source: file.path.clone(),
                        destination: destination.clone(),
                        uid: file.uid,
                        gid: file.gid,
                        mode: file.mode,
                    })
            })
            .collect(),
    };
    if !copies.entries.is_empty() {
        copies.validate()?;
    }
    private_directory(staging).await?;
    let has = |path: &str| files.iter().any(|file| file.path == path);
    let mut setup = String::from("#!/bin/sh\nset -eu\n");
    let service = [
        "firemage/control.json",
        "firemage/mounts.json",
        "firemage/terminal.json",
        "firemage/terminal-enabled",
    ]
    .into_iter()
    .any(has);
    let helper = if has("firemage/firemage-guest") {
        firemage_wire::SEEDED_GUEST_AGENT_PATH
    } else {
        firemage_wire::GUEST_AGENT_PATH
    };
    if has(VOLUMES) || has(ASSETS) || !copies.entries.is_empty() || service {
        setup += &format!(
            "if [ ! -x {helper} ]; then printf '[firemage] install a compatible firemage-guest at {helper} and configure your guest init\\n' >&2; exit 1; fi\n"
        );
    }
    // Volumes mount first so installs and services see them; a failure stops the boot.
    if has(VOLUMES) {
        setup += &format!("{helper} --volumes /firemage/input/firemage/volumes.json\n");
    }
    if has(ASSETS) {
        setup += &format!("{helper} --install-assets /firemage/input/firemage/assets.json\n");
    }
    if !copies.entries.is_empty() {
        setup += &format!("{helper} --install-files /firemage/input/{FILE_MANIFEST_PATH}\n");
    }
    let mut total = userdata.map_or(0, |value| value.len() as u64);
    anyhow::ensure!(
        total <= maximum,
        "combined guest boot inputs exceed {maximum} bytes"
    );
    for file in files {
        file.validate()?;
        anyhow::ensure!(
            file.path != "user-data"
                && file.path != "firemage/setup.sh"
                && file.path != FILE_MANIFEST_PATH,
            "reserved seed path"
        );
        let path = staging.join(&file.path);
        private_directory(path.parent().context("missing seed parent")?).await?;
        let bytes = match file.encoding {
            firemage_wire::FileEncoding::Utf8 => {
                std::borrow::Cow::Borrowed(file.content.as_bytes())
            }
            firemage_wire::FileEncoding::Base64 => {
                use base64::Engine;
                std::borrow::Cow::Owned(
                    base64::engine::general_purpose::STANDARD.decode(&file.content)?,
                )
            }
        };
        total = total
            .checked_add(bytes.len() as u64)
            .context("combined guest boot inputs are too large")?;
        anyhow::ensure!(
            total <= maximum,
            "combined guest boot inputs exceed {maximum} bytes"
        );
        private_file(&path, &bytes).await?;
        if file.path == "firemage/firemage-guest" {
            tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).await?;
        }
        if file.path == PUBLIC_CA {
            tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).await?;
        }
    }
    if !copies.entries.is_empty() {
        private_directory(&staging.join("firemage")).await?;
        private_file(
            &staging.join(FILE_MANIFEST_PATH),
            &serde_json::to_vec(&copies)?,
        )
        .await?;
    }
    if service {
        let start = r#"if [ -f /firemage/input/firemage/control.json ]; then
    mkdir -p /dev/pts
    if ! mount -t devpts devpts /dev/pts 2>/dev/null; then :; fi
    /firemage/input/firemage/firemage-guest --control /firemage/input/firemage/control.json </dev/null &
else
if [ ! -f /firemage/input/firemage/mounts.json ] || [ -f /firemage/input/firemage/terminal-enabled ]; then
mkdir -p /dev/pts
firemage_devpts_mounted=0
while read -r device target rest; do
    if [ "$target" = /dev/pts ]; then firemage_devpts_mounted=1; break; fi
done < /proc/mounts
if [ "$firemage_devpts_mounted" -eq 0 ]; then mount -t devpts devpts /dev/pts; fi
fi
if [ -f /firemage/input/firemage/mounts.json ]; then
    mkdir -p /run/firemage-mounts
    chmod 700 /run/firemage-mounts
    rm -f /run/firemage-mounts/ready
    /firemage/input/firemage/firemage-guest --files /firemage/input/firemage/mounts.json </dev/null &
    if [ -f /firemage/input/firemage/terminal-enabled ]; then
        /firemage/input/firemage/firemage-guest </dev/null &
    fi
else
    /firemage/input/firemage/firemage-guest </dev/null &
fi
fi
"#;
        setup += &start.replace(firemage_wire::SEEDED_GUEST_AGENT_PATH, helper);
    }
    // Runs after the helper starts so a slow trust tool does not delay guest control.
    if has(TRUST_SCRIPT) {
        setup += "/bin/sh /firemage/input/firemage/trust-ca.sh || printf '[firemage] egress CA not added to the system trust store\\n' >&2\n";
    }
    if let Some(userdata) = userdata {
        private_file(&staging.join("user-data"), userdata.as_bytes()).await?;
    }
    private_directory(&staging.join("firemage")).await?;
    private_file(&staging.join("firemage/setup.sh"), setup.as_bytes()).await?;
    if has(PUBLIC_CA) || has("firemage/firemage-guest") {
        // Search-only parents reach the public CA/helper by name; sensitive siblings stay private.
        for directory in [staging.to_path_buf(), staging.join("firemage")] {
            tokio::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o711)).await?;
        }
    }
    Ok(total)
}
async fn private_directory(path: &Path) -> anyhow::Result<()> {
    tokio::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .await?;
    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).await?;
    Ok(())
}
async fn private_file(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .await?;
    file.write_all(bytes).await?;
    file.flush().await?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/seed_tests.rs"]
mod tests;
