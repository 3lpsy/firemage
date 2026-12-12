use anyhow::Context;
use std::{path::Path, process::Stdio};
use tokio::io::AsyncWriteExt;

/// `mkfs.ext4 -d` keeps host ownership, so a non-root daemon's uid would own guest secrets.
/// Rewrites every inode from `staging` on `disk` to root:root.
pub(crate) async fn ensure_root_owned(staging: &Path, disk: &Path) -> anyhow::Result<()> {
    let mut paths = vec![String::from("/")];
    collect(staging, "", &mut paths)?;
    let mut script = String::new();
    for path in &paths {
        script += &format!("set_inode_field {path} uid 0\nset_inode_field {path} gid 0\n");
    }
    let mut child = tokio::process::Command::new("debugfs")
        .args(["-w", "-f", "-"])
        .arg(disk)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("debugfs is required to build seed disks")?;
    let mut stdin = child.stdin.take().context("debugfs stdin")?;
    stdin.write_all(script.as_bytes()).await?;
    drop(stdin);
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(600),
        child.wait_with_output(),
    )
    .await??;
    // debugfs exits 0 on command errors; anything past its version banner is a failure.
    let stderr = String::from_utf8_lossy(&output.stderr);
    let errors: Vec<_> = stderr
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("debugfs "))
        .collect();
    anyhow::ensure!(
        output.status.success() && errors.is_empty(),
        "setting seed ownership failed: {}",
        errors.join("; ")
    );
    Ok(())
}

fn collect(directory: &Path, prefix: &str, paths: &mut Vec<String>) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().context("non-UTF8 seed path")?;
        firemage_errors::ensure_valid!(
            name.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
            "unsupported seed path {name:?}"
        );
        let path = format!("{prefix}/{name}");
        let kind = entry.file_type()?;
        firemage_errors::ensure_valid!(
            kind.is_dir() || kind.is_file(),
            "seed entries must be files or directories"
        );
        if kind.is_dir() {
            collect(&entry.path(), &path, paths)?;
        }
        paths.push(path);
    }
    Ok(())
}
