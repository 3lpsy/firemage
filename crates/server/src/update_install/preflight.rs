use std::{io::Read, os::unix::fs::PermissionsExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(super) async fn candidate(
    path: &std::path::Path,
    version: &str,
    config: &firemage_config::Server,
    migration_copy: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    let mut header = [0; 20];
    let file = std::fs::File::open(path)?;
    (&file).read_exact(&mut header)?;
    anyhow::ensure!(
        &header[..4] == b"\x7fELF" && header[4] == 2 && header[5] == 1,
        "update is not a supported 64-bit Linux executable"
    );
    let machine = u16::from_le_bytes([header[18], header[19]]);
    anyhow::ensure!(
        machine
            == if cfg!(target_arch = "x86_64") {
                62
            } else if cfg!(target_arch = "aarch64") {
                183
            } else {
                0
            },
        "update executable architecture differs from host"
    );
    file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    file.sync_all()?;
    let mut version_child = tokio::process::Command::new(path)
        .arg("--version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut output = Vec::new();
    let status = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        version_child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("update version output was not piped"))?
            .take(1025)
            .read_to_end(&mut output)
            .await?;
        anyhow::ensure!(output.len() <= 1024, "update version output exceeds limit");
        Ok::<_, anyhow::Error>(version_child.wait().await?)
    })
    .await??;
    anyhow::ensure!(
        status.success()
            && String::from_utf8_lossy(&output).trim() == format!("firemage {version}"),
        "update executable version does not match signed metadata"
    );
    let mut command = tokio::process::Command::new(path);
    command
        .arg("--internal-update-preflight")
        .args(std::env::args_os().skip(1))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    let input =
        serde_json::to_vec(&serde_json::json!({"config":config,"migration_copy":migration_copy}))?;
    let status = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("update preflight input was not piped"))?
            .write_all(&input)
            .await?;
        child.wait().await
    })
    .await??;
    anyhow::ensure!(
        status.success(),
        "update binary rejected the current server configuration"
    );
    Ok(())
}
