use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_logging::Dedup;
use firemage_wire::VmSpec;
use std::sync::LazyLock;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// VMs whose guest socket answered from a foreign process; logged once per VM, not per retry.
static FOREIGN_PEERS: LazyLock<Dedup<String>> = LazyLock::new(Dedup::default);

impl Runtime {
    pub(crate) async fn connect_guest(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        port: u32,
    ) -> anyhow::Result<tokio::net::UnixStream> {
        let socket = self.shell_socket(row, spec);
        let stream = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            use std::os::fd::AsRawFd;
            let parent = tokio::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(socket.parent().context("missing guest socket parent")?)
                .await?;
            let short_path =
                std::path::PathBuf::from(format!("/proc/self/fd/{}", parent.as_raw_fd()))
                    .join(socket.file_name().context("missing guest socket name")?);
            let mut stream = tokio::net::UnixStream::connect(short_path).await?;
            drop(parent);
            let peer = stream
                .peer_cred()?
                .pid()
                .context("guest socket has no process identity")?;
            let is_owned = row.pid == Some(peer)
                && row
                    .process_start
                    .as_deref()
                    .is_some_and(|start| firemage_runtime_process::is_alive(peer, start));
            if !is_owned {
                if FOREIGN_PEERS.is_new(&row.id, "foreign") {
                    tracing::warn!(vm = %row.id, port, peer, "guest connect rejected: peer outside VM process");
                }
                anyhow::bail!("guest socket is outside the assigned VM process");
            }
            FOREIGN_PEERS.is_cleared(&row.id);
            stream
                .write_all(format!("CONNECT {}\n", port).as_bytes())
                .await?;
            let mut line = Vec::new();
            loop {
                let byte = stream.read_u8().await?;
                if byte == b'\n' {
                    break;
                }
                if line.len() >= 128 { return Err(firemage_errors::upstream!("invalid guest connection response")); }
                line.push(byte);
            }
            if !(std::str::from_utf8(&line)
                    .ok()
                    .and_then(|line| line.strip_prefix("OK "))
                    .and_then(|port| port.parse::<u32>().ok())
                    .is_some_and(|port| port > 0)) { return Err(firemage_errors::upstream!("guest shell connection rejected")); }
            anyhow::Ok(stream)
        })
        .await
        .expected(firemage_errors::Kind::Upstream, "guest helper did not respond; verify guest vsock support and init setup")??;
        Ok(stream)
    }
}
