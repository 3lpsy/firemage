#![allow(unsafe_code)]
use crate::Runtime;
use firemage_runtime_svcmap::{Map, Session};
use firemage_svcmap_worker::WorkerConfig;
use firemage_wire::ServiceMapDefinition;
use std::sync::{Arc, atomic::AtomicBool};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

impl Runtime {
    pub(crate) async fn stop_service_map(&self, id: &str) {
        let map = self.services.maps.lock().await.remove(id);
        if let Some(map) = map {
            map.session.revoke().await;
            let _ = map.worker.shutdown().await;
            map.session.tasks.close();
            map.session.tasks.wait().await;
            map.session.finish_observations();
            map.session.flush_events().await;
        }
    }
    pub(crate) async fn reconcile_service_map(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let _configuration = self.lock(&format!("service-map:{id}")).await;
        let result = self.reconcile_service_map_inner(owner, id).await;
        if result.is_err() {
            self.stop_service_map(id).await;
        }
        let mut errors = self.services.errors.lock().await;
        // The stored error doubles as the log-on-change state for this 1 s reconcile path.
        match &result {
            Ok(()) => {
                if errors.remove(id).is_some() {
                    tracing::info!(service_map = id, "service map recovered");
                }
            }
            Err(error) => {
                let text = error.to_string();
                if errors.get(id) != Some(&text) {
                    tracing::warn!(service_map = id, owner, error = %format_args!("{error:#}"), "service map reconcile failed");
                }
                errors.insert(id.into(), text);
            }
        }
        result
    }
    async fn reconcile_service_map_inner(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        if !self
            .services
            .enabled
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        let row = firemage_queries::service_map(&self.db, owner, id).await?;
        let definition: ServiceMapDefinition = serde_json::from_str(&row.spec)?;
        if !definition.enabled {
            self.stop_service_map(id).await;
            return Ok(());
        }
        self.validate_service_definition(owner, &definition).await?;
        let targets = self.service_targets(owner, id, &definition).await?;
        if definition.listener.is_udp() {
            for family in [
                firemage_wire::AddressFamily::Ipv4,
                firemage_wire::AddressFamily::Ipv6,
            ] {
                if targets
                    .values()
                    .any(|target| target.address.is_ipv6() == family.is_ipv6())
                {
                    firemage_network::ensure_udp_service_support(family).await?;
                }
            }
        }
        let existing = self
            .services
            .maps
            .lock()
            .await
            .get(id)
            .filter(|map| {
                map.worker.is_running()
                    && map
                        .session
                        .active
                        .load(std::sync::atomic::Ordering::Acquire)
                    && map.session.definition == definition
            })
            .map(|map| (map.session.clone(), map.tls_digest));
        let mut material = None;
        if let Some((session, tls_digest)) = existing {
            // Explicit saves reload changed secrets while unchanged saves preserve live streams.
            let is_same_material =
                if session.revision.load(std::sync::atomic::Ordering::Acquire) == row.revision {
                    true
                } else {
                    let current = self.service_tls_material(owner, &definition).await?;
                    let is_same = super::preflight::tls_digest(&current) == tls_digest;
                    material = Some(current);
                    is_same
                };
            if is_same_material {
                session.replace_targets(targets).await;
                session
                    .revision
                    .store(row.revision, std::sync::atomic::Ordering::Release);
                return Ok(());
            }
        }
        self.stop_service_map(id).await;
        let policy = self.config.service_map_policy();
        let host_permits = self
            .services
            .host_connections
            .get_or_init(|| async { Arc::new(Semaphore::new(policy.max_connections as usize)) })
            .await
            .clone();
        let udp_host_permits = self
            .services
            .host_udp
            .get_or_init(|| async {
                Arc::new(Semaphore::new(policy.max_udp_associations as usize))
            })
            .await
            .clone();
        let generation =
            u64::from_le_bytes(uuid::Uuid::new_v4().as_bytes()[..8].try_into()?).max(1);
        let worker_vms = firemage_logging::WorkerVms::bind(
            "service",
            generation.to_string(),
            firemage_vm_log_layer::VmLogSource::Service,
            firemage_runtime_svcmap::target_vms(&targets),
        );
        let session = Arc::new(Session {
            blocked_vms: self.services.blocked_vms.clone(),
            id: id.into(),
            owner: owner.into(),
            generation,
            revision: row.revision.into(),
            record_client_addresses: policy.record_client_addresses,
            targets: std::sync::Mutex::new(targets),
            active: AtomicBool::new(true),
            cancel: CancellationToken::new(),
            tasks: tokio_util::task::TaskTracker::new(),
            db: self.db.clone(),
            permits: Arc::new(Semaphore::new(definition.limits.max_connections as usize)),
            host_permits,
            udp_host_permits,
            leases: Default::default(),
            closed: Default::default(),
            udp_budget: Default::default(),
            udp_contexts: Default::default(),
            pending_events: Default::default(),
            last_events: Default::default(),
            definition: definition.clone(),
            worker_vms: Some(worker_vms),
        });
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
        let material = match material {
            Some(material) => material,
            None => self.service_tls_material(owner, &definition).await?,
        };
        let tls_digest = super::preflight::tls_digest(&material);
        let bind = definition.listener.bind();
        let tcp = if definition.listener.is_udp() {
            None
        } else {
            Some(firemage_runtime_svcmap::bind_tcp(bind.socket_addr())?)
        };
        let udp = if definition.listener.is_udp() {
            Some(firemage_runtime_svcmap::bind_udp(bind.socket_addr())?)
        } else {
            None
        };
        let worker = Arc::new(
            firemage_svcmap_worker::spawn(
                WorkerConfig {
                    definition: definition.clone(),
                    generation,
                    resources: policy.worker_limits.clone(),
                    record_client_addresses: policy.record_client_addresses,
                    material,
                    uid,
                    gid,
                },
                tcp,
                session.clone(),
            )
            .await?,
        );
        let certificates = worker
            .certificate_expiry()
            .map(|expiry| firemage_wire::ServiceCertificateStatus {
                hostnames: definition
                    .listener
                    .tls()
                    .into_iter()
                    .flat_map(|tls| tls.identities.iter())
                    .flat_map(|identity| identity.hostnames.clone())
                    .collect(),
                expires_at_ms: expiry.saturating_mul(1000),
            })
            .into_iter()
            .collect();
        session.spawn_event_writer(Arc::downgrade(&worker));
        if let Some(socket) = udp {
            firemage_runtime_svcmap::udp::spawn(session.clone(), worker.clone(), socket);
        }
        let mut maps = self.services.maps.lock().await;
        if !self
            .services
            .enabled
            .load(std::sync::atomic::Ordering::Acquire)
        {
            drop(maps);
            session.revoke().await;
            worker.shutdown().await;
            session.tasks.close();
            session.tasks.wait().await;
            session.finish_observations();
            session.flush_events().await;
            return Ok(());
        }
        maps.insert(
            id.into(),
            Map {
                worker,
                session,
                tls_digest,
                certificates,
            },
        );
        Ok(())
    }
}
