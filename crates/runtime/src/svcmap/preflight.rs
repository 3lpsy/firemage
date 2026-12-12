#![allow(unsafe_code)]
use crate::Runtime;
use firemage_svcmap_worker::{Broker, ServiceObservation, TlsMaterial, WorkerConfig};
use firemage_wire::ServiceMapDefinition;
use std::{io, sync::Arc};

pub(super) fn tls_digest(material: &TlsMaterial) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for (name, value) in &material.secrets {
        for field in [name, value] {
            digest.update((field.len() as u64).to_le_bytes());
            digest.update(field.as_bytes());
        }
    }
    digest.finalize().into()
}

struct ValidationBroker;
#[async_trait::async_trait]
impl Broker for ValidationBroker {
    async fn connect(&self, _: &str, _: u64, _: u64) -> io::Result<std::net::TcpStream> {
        Err(io::Error::other(
            "service validation does not forward traffic",
        ))
    }
    fn release(&self, _: u64) {}
    fn observe(&self, _: ServiceObservation) {}
}
impl Runtime {
    pub(crate) async fn preflight_service_definition(
        &self,
        owner: &str,
        definition: &ServiceMapDefinition,
    ) -> anyhow::Result<()> {
        if !definition.enabled
            || !self
                .services
                .enabled
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        if definition.listener.is_udp() {
            for family in [
                firemage_wire::AddressFamily::Ipv4,
                firemage_wire::AddressFamily::Ipv6,
            ] {
                if definition.routes.iter().any(|route| {
                    matches!(
                        (route.guest_family, family),
                        (
                            firemage_wire::GuestFamily::Ipv4,
                            firemage_wire::AddressFamily::Ipv4
                        ) | (
                            firemage_wire::GuestFamily::Ipv6,
                            firemage_wire::AddressFamily::Ipv6
                        )
                    )
                }) {
                    firemage_network::ensure_udp_service_support(family).await?;
                }
            }
        }
        let policy = self.config.service_map_policy();
        let uid = policy
            .worker_uid
            .unwrap_or_else(|| unsafe { libc::geteuid() });
        let gid = policy
            .worker_gid
            .unwrap_or_else(|| unsafe { libc::getegid() });
        anyhow::ensure!(
            uid > 0 && gid > 0,
            "configure a non-root service worker identity"
        );
        let material = self.service_tls_material(owner, definition).await?;
        let listener = if definition.listener.is_udp() {
            None
        } else {
            Some(firemage_runtime_svcmap::bind_tcp(
                std::net::SocketAddr::new(
                    if definition.listener.bind().address.is_ipv6() {
                        std::net::Ipv6Addr::LOCALHOST.into()
                    } else {
                        std::net::Ipv4Addr::LOCALHOST.into()
                    },
                    0,
                ),
            )?)
        };
        let worker = firemage_svcmap_worker::spawn(
            WorkerConfig {
                definition: definition.clone(),
                generation: 1,
                material,
                uid,
                gid,
                resources: policy.worker_limits,
                record_client_addresses: policy.record_client_addresses,
            },
            listener,
            Arc::new(ValidationBroker),
        )
        .await?;
        worker.shutdown().await;
        Ok(())
    }
    pub(super) async fn service_tls_material(
        &self,
        owner: &str,
        definition: &ServiceMapDefinition,
    ) -> anyhow::Result<TlsMaterial> {
        let mut material = TlsMaterial::default();
        for name in definition.secret_names() {
            let secret = self
                .secrets()
                .await?
                .resolve(owner, name)
                .await?
                .into_inner();
            firemage_errors::ensure_valid!(
                secret.len() <= 256 * 1024,
                "service TLS secret is too large"
            );
            material.secrets.insert(name.into(), secret);
        }
        Ok(material)
    }
}
