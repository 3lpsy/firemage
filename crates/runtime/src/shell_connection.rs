use crate::Runtime;
use std::{
    collections::HashMap,
    io,
    net::Shutdown,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

type Leases = HashMap<String, HashMap<uuid::Uuid, std::os::unix::net::UnixStream>>;
pub(crate) type Connections = Arc<Mutex<Leases>>;

/// A shell stream whose host socket can be revoked independently of the guest helper.
pub struct ShellConnection {
    stream: tokio::net::UnixStream,
    leases: Connections,
    vm: String,
    id: uuid::Uuid,
}
impl ShellConnection {
    pub fn into_split(self) -> (tokio::io::ReadHalf<Self>, tokio::io::WriteHalf<Self>) {
        tokio::io::split(self)
    }
}
impl Drop for ShellConnection {
    fn drop(&mut self) {
        let mut leases = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(vm) = leases.get_mut(&self.vm) {
            vm.remove(&self.id);
            if vm.is_empty() {
                leases.remove(&self.vm);
            }
        }
    }
}
impl AsyncRead for ShellConnection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl AsyncWrite for ShellConnection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
impl Runtime {
    pub(crate) fn track_shell_connection(
        &self,
        vm: &str,
        stream: tokio::net::UnixStream,
    ) -> io::Result<ShellConnection> {
        let stream = stream.into_std()?;
        let duplicate = stream.try_clone()?;
        let stream = tokio::net::UnixStream::from_std(stream)?;
        let id = uuid::Uuid::new_v4();
        self.shell_connections
            .lock()
            .map_err(|_| io::Error::other("shell lease lock failed"))?
            .entry(vm.into())
            .or_default()
            .insert(id, duplicate);
        Ok(ShellConnection {
            stream,
            leases: self.shell_connections.clone(),
            vm: vm.into(),
            id,
        })
    }
    pub(crate) fn revoke_shell_connections(&self, id: &str) {
        if let Some(sockets) = self
            .shell_connections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
        {
            for socket in sockets.values() {
                let _ = socket.shutdown(Shutdown::Both);
            }
            if !sockets.is_empty() {
                tracing::info!(
                    vm = id,
                    connections = sockets.len(),
                    "shell connections revoked"
                );
            }
        }
    }
}
