use crate::KeyLoad;
use firemage_identity_worker::Worker;
use std::{
    collections::HashSet,
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::Arc,
    time::Duration,
};
use tokio::io::AsyncReadExt;

#[derive(Clone)]
pub struct TlsWorker {
    worker: Worker,
    targets: Arc<HashSet<String>>,
}
impl TlsWorker {
    pub async fn launch(uid: u32, gid: u32, label: String, input: KeyLoad) -> anyhow::Result<Self> {
        input.validate()?;
        let targets = Arc::new(
            input
                .targets
                .iter()
                .map(|target| target.id.clone())
                .collect(),
        );
        let system_roots_pem = if input.targets.iter().any(|target| {
            target.roots_mode == firemage_managed_identity_types::TlsRootsMode::SystemAndProvided
        }) {
            tokio::task::spawn_blocking(system_roots).await??
        } else {
            String::new()
        };
        let initial = crate::configuration::Initialization {
            key: input,
            system_roots_pem,
        };
        let encoded = zeroize::Zeroizing::new(serde_json::to_vec(&initial)?);
        drop(initial);
        let worker = Worker::launch(
            uid,
            gid,
            label,
            firemage_worker_sandbox::WorkerProgram::IdentityTls,
            encoded,
        )
        .await?;
        Ok(Self { worker, targets })
    }
    pub fn is_alive(&self) -> bool {
        self.worker.is_alive()
    }
    pub async fn stop(&self) {
        self.worker.stop().await;
    }
    pub async fn connect(
        &self,
        target: &str,
        encrypted: UnixStream,
    ) -> anyhow::Result<tokio::net::UnixStream> {
        anyhow::ensure!(
            self.targets.contains(target),
            "TLS origin was not granted to this worker"
        );
        let (parent, child) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        let mut parent = tokio::net::UnixStream::from_std(parent)?;
        self.worker
            .send_fds(
                target.as_bytes(),
                &[encrypted.as_raw_fd(), child.as_raw_fd()],
            )
            .await?;
        let ready = tokio::time::timeout(Duration::from_secs(12), parent.read_u8())
            .await
            .map_err(|_| crate::ConnectFailure::Deadline)?
            .map_err(|_| crate::ConnectFailure::WorkerUnavailable)?;
        match ready {
            1 => {}
            2 => anyhow::bail!(crate::ConnectFailure::Deadline),
            3 => anyhow::bail!(crate::ConnectFailure::Handshake),
            4 => anyhow::bail!(crate::ConnectFailure::CertificateNotPresented),
            _ => anyhow::bail!(crate::ConnectFailure::WorkerUnavailable),
        }
        Ok(parent)
    }
}
fn system_roots() -> anyhow::Result<String> {
    use base64::Engine;
    let loaded = rustls_native_certs::load_native_certs();
    anyhow::ensure!(
        !loaded.certs.is_empty() && loaded.certs.len() <= 1024,
        "host system TLS roots are unavailable or exceed 1024 certificates"
    );
    let mut pem = String::new();
    for cert in loaded.certs {
        anyhow::ensure!(cert.len() <= 65536, "a system TLS root exceeds 64 KiB");
        pem.push_str("-----BEGIN CERTIFICATE-----\n");
        let encoded = base64::engine::general_purpose::STANDARD.encode(cert.as_ref());
        for line in encoded.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(line)?);
            pem.push('\n');
        }
        pem.push_str("-----END CERTIFICATE-----\n");
        anyhow::ensure!(
            pem.len() <= 1024 * 1024,
            "host system TLS roots exceed 1 MiB"
        );
    }
    Ok(pem)
}
