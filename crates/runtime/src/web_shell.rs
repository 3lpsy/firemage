use crate::Runtime;
use anyhow::Context;
use firemage_wire::{
    Asset, BootFile, FileEncoding, IsolationMode, ShellSessionDefinition, ShellTarget, VmSpec,
};
use std::path::PathBuf;
use tokio::io::AsyncReadExt;

pub(crate) const SHELL_CID: u32 = 3;
pub(crate) const JAILED_SHELL_SOCKET: &str = "/shell/vsock.sock";
impl Runtime {
    /// Trusted guest sockets fit the same data-directory budget as the managed API socket.
    pub(crate) fn ensure_shell_socket_fits(&self, spec: &VmSpec) -> anyhow::Result<()> {
        if !crate::guest_control::is_provisioned(spec)
            || spec.socket.is_some()
            || spec.security.mode == IsolationMode::Jailed
        {
            return Ok(());
        }
        firemage_runtime_host_checks::ensure_socket_path_fits(&self.config.data_dir())
    }

    pub(crate) async fn guest_binary_file(&self) -> anyhow::Result<BootFile> {
        use base64::Engine;
        let bytes = if let Some(path) = &self.config.firemage_guest_bin_path {
            let file = tokio::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
                .await
                .context("cannot open firemage_guest_bin_path")?;
            let metadata = file.metadata().await?;
            anyhow::ensure!(
                metadata.is_file() && metadata.len() <= 32 * 1024 * 1024,
                "firemage_guest_bin_path must be a regular binary up to 32 MiB"
            );
            let mut bytes = Vec::new();
            file.take(32 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .await?;
            anyhow::ensure!(
                bytes.len() <= 32 * 1024 * 1024,
                "guest binary exceeds 32 MiB"
            );
            bytes
        } else {
            firemage_guest_bundle::bytes()
                .map_err(anyhow::Error::msg)?
                .to_vec()
        };
        firemage_guest_bundle::validate(&bytes)
            .map_err(anyhow::Error::msg)
            .context("guest helper must be a static Linux executable")?;
        Ok(BootFile {
            path: "firemage/firemage-guest".into(),
            content: base64::engine::general_purpose::STANDARD.encode(bytes),
            encoding: FileEncoding::Base64,
            destination: None,
            uid: 0,
            gid: 0,
            mode: 0o755,
        })
    }

    pub(crate) fn ensure_web_terminal_init(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        if spec.is_provisioned()
            && matches!(spec.rootfs, Some(Asset::Oci { .. }))
            && self.directory(id).join("rootfs.ext4").try_exists()?
        {
            firemage_errors::ensure_state!(
                self.prepared_init_version(id, spec).is_some_and(|version| {
                    matches!(
                        version.as_slice(),
                        b"1\n" | b"2\n" | b"3\n" | b"4\n" | b"5\n" | b"6\n"
                    )
                }),
                "this prepared OCI disk has no supported managed init; a compatible guest init must run the input disk setup script"
            );
        }
        Ok(())
    }

    pub(crate) fn shell_socket(&self, row: &firemage_orm::vms::Model, spec: &VmSpec) -> PathBuf {
        if spec.security.mode == IsolationMode::Jailed {
            self.jail_root(row).join("shell/vsock.sock")
        } else {
            let legacy = self.directory(&row.id).join("shell/vsock.sock");
            // Keep every previously bindable path stable for running and prepared VMMs.
            if legacy.as_os_str().len() < firemage_runtime_host_checks::UNIX_PATH_MAX {
                legacy
            } else {
                self.compact_guest_directory(&row.id).join("s")
            }
        }
    }

    pub(crate) fn compact_guest_directory(&self, id: &str) -> PathBuf {
        use sha2::{Digest, Sha256};
        let name = hex::encode(Sha256::digest(id.as_bytes()));
        self.config.data_dir().join("g").join(&name[..20])
    }

    pub(crate) async fn prepare_shell_directory(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if !crate::guest_control::is_provisioned(spec) {
            return Ok(());
        }
        let socket = self.shell_socket(row, spec);
        anyhow::ensure!(
            spec.security.mode == IsolationMode::Jailed
                || socket.as_os_str().len() < firemage_runtime_host_checks::UNIX_PATH_MAX,
            "guest socket path exceeds Linux limit"
        );
        let parent = socket.parent().context("missing shell socket parent")?;
        if parent.exists() {
            tokio::fs::remove_dir_all(parent).await?;
        }
        tokio::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .await?;
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).await?;
        if spec.security.mode == IsolationMode::Jailed {
            crate::isolation::own(parent, self.jail_uid(&row.id)?, 0o700)?;
        }
        Ok(())
    }

    pub(crate) fn shell_device_path(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> PathBuf {
        if spec.security.mode == IsolationMode::Jailed {
            JAILED_SHELL_SOCKET.into()
        } else {
            self.shell_socket(row, spec)
        }
    }

    /// Shell access needs `web_terminal`, no custom API socket, and a running VM; the main
    /// process also needs `workload.tty`.
    pub async fn ensure_shell_access(
        &self,
        owner: &str,
        id: &str,
        target: &ShellTarget,
    ) -> anyhow::Result<()> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_state!(
            spec.web_terminal.is_some() && spec.socket.is_none(),
            "Web Terminal is disabled"
        );
        if *target == ShellTarget::Main && firemage_wire::main_config(&spec).is_none() {
            return Err(NoMainTerminal.into());
        }
        firemage_errors::ensure_state!(row.state == "running", "Web Shell requires a running VM");
        Ok(())
    }

    // Resolve the assigned socket under the VM lock; clients never supply host paths. The spec and
    // added sessions come from the same locked read so the relay's launch matches this connection.
    pub async fn connect_shell(
        &self,
        owner: &str,
        id: &str,
        target: &ShellTarget,
    ) -> anyhow::Result<(crate::ShellConnection, VmSpec, Vec<ShellSessionDefinition>)> {
        let _guard = self.lock(id).await;
        self.ensure_shell_access(owner, id, target).await?;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let added = firemage_queries::added_shell_sessions(&self.db, owner, id).await?;
        if spec.security.mode == IsolationMode::Jailed {
            self.ensure_jail_process(&row, true).await?;
        }
        let stream = self
            .connect_guest(
                &row,
                &spec,
                if self.is_managed_control_boot(&row) {
                    firemage_guest_control_protocol::TERMINAL_PORT
                } else {
                    firemage_guest_protocol::PORT
                },
            )
            .await?;
        Ok((self.track_shell_connection(id, stream)?, spec, added))
    }
}

/// `vm attach` on a VM whose main process runs without a PTY.
#[derive(Debug)]
pub struct NoMainTerminal;

impl std::fmt::Display for NoMainTerminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the main process has no terminal (workload.tty is off); follow its output with `firemage vm logs VM --follow`",
        )
    }
}

impl std::error::Error for NoMainTerminal {}

#[cfg(test)]
mod tests;
