#![allow(unsafe_code)]
use crate::Server;
use anyhow::Context;
use std::{
    net::SocketAddr,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// Where `serve` listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listener {
    Unix(PathBuf),
    Tcp { address: SocketAddr, is_tls: bool },
}

impl Server {
    pub fn unix_socket_mode(&self) -> anyhow::Result<u32> {
        match self.unix_socket_mode.as_deref().unwrap_or("0600") {
            "0600" | "600" => Ok(0o600),
            "0660" | "660" => Ok(0o660),
            _ => anyhow::bail!("unix_socket_mode must be an octal string: 0600 or 0660"),
        }
    }

    /// The listener `serve` binds; refuses half a TLS pair and public listeners without TLS.
    pub fn ensure_listener(&self) -> anyhow::Result<Listener> {
        anyhow::ensure!(
            self.tls_cert.is_some() == self.tls_key.is_some(),
            "tls-cert and tls-key must be set together"
        );
        if let Some(path) = &self.unix_socket {
            anyhow::ensure!(
                self.listen.is_none() && self.tls_cert.is_none(),
                "choose a Unix socket or TCP listener"
            );
            return Ok(Listener::Unix(path.clone()));
        }
        let address: SocketAddr = self
            .listen
            .as_deref()
            .unwrap_or(crate::DEFAULT_LISTEN)
            .parse()
            .map_err(|_| anyhow::anyhow!("listen must be an IP address and port"))?;
        let is_tls = self.tls_cert.is_some();
        anyhow::ensure!(
            address.ip().to_canonical().is_loopback() || is_tls,
            "public listeners require TLS; bind loopback behind a reverse proxy"
        );
        Ok(Listener::Tcp { address, is_tls })
    }

    pub(crate) fn validate_unix_socket(&self) -> anyhow::Result<()> {
        let mode = self.unix_socket_mode()?;
        anyhow::ensure!(
            self.unix_socket.is_some()
                || (self.unix_socket_mode.is_none() && self.unix_socket_gid.is_none()),
            "Unix socket permissions require unix_socket"
        );
        anyhow::ensure!(
            mode != 0o660 || self.unix_socket_gid.is_some(),
            "unix_socket_mode 0660 requires an explicit unix_socket_gid"
        );
        anyhow::ensure!(
            self.unix_socket_gid != Some(u32::MAX),
            "invalid Unix socket group ID"
        );
        Ok(())
    }
}

/// The canonical directory of the API socket `path`. It must already exist, belong to the
/// current (service) user and not be group/world writable; clients only get traversal.
pub fn ensure_socket_directory(path: &Path) -> anyhow::Result<PathBuf> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = std::fs::canonicalize(parent)
        .context("create the socket directory before starting Firemage")?;
    let metadata = std::fs::metadata(&parent)?;
    // SAFETY: geteuid has no arguments or memory safety preconditions.
    let uid = unsafe { libc::geteuid() };
    anyhow::ensure!(
        metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o022 == 0,
        "socket directory must belong to the Firemage service user and must not be group/world writable"
    );
    Ok(parent)
}
