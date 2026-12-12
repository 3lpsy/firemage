use super::{broker::now_ms, state::Session};
use firemage_svcmap_worker::{
    ServiceConnectionState, ServiceObservation, ServiceProtocol, ServiceTermination,
};
use firemage_wire::{ServiceEvent, ServiceMonitoring};
use std::sync::Arc;

impl Session {
    pub(super) fn record(&self, observation: ServiceObservation) {
        if self.definition.monitoring == ServiceMonitoring::Off {
            return;
        }
        let Ok(leases) = self.lock_state(&self.leases) else {
            return;
        };
        let context = leases
            .get(&observation.connection_id)
            .map(|lease| lease.context.clone());
        drop(leases);
        let context = context
            .or_else(|| {
                self.udp_contexts
                    .lock()
                    .ok()?
                    .get(&observation.connection_id)
                    .cloned()
            })
            .or_else(|| {
                self.closed
                    .lock()
                    .ok()?
                    .iter()
                    .find(|(id, _)| *id == observation.connection_id)
                    .map(|(_, context)| context.clone())
            });
        let Some(context) = context else { return };
        if context.route_id != observation.route_id {
            return;
        }
        let protocol = match observation.protocol {
            ServiceProtocol::Tcp => "tcp",
            ServiceProtocol::Udp => "udp",
            ServiceProtocol::TlsPassthrough | ServiceProtocol::TlsStream => "tls",
            ServiceProtocol::Http => "http",
            ServiceProtocol::Websocket => "websocket",
        };
        let termination = observation.termination.map(|reason| {
            match reason {
                ServiceTermination::PeerEof => "peer-eof",
                ServiceTermination::IoError => "io-error",
                ServiceTermination::IdleTimeout => "idle-timeout",
                ServiceTermination::Cancelled => "cancelled",
                ServiceTermination::Limit => "denied",
            }
            .to_owned()
        });
        let http = observation.http;
        let event = ServiceEvent {
            id: 0,
            service_map_id: self.id.clone(),
            route_id: Some(context.route_id),
            vm_id: Some(context.target.vm_id),
            run_id: context.target.run_id,
            connection_id: context.id,
            generation: self.generation,
            protocol: protocol.into(),
            state: if observation.state == ServiceConnectionState::Open {
                "open"
            } else {
                "closed"
            }
            .into(),
            started_at_ms: context.started_at_ms,
            updated_at_ms: now_ms(),
            bytes_in: observation.bytes_in,
            bytes_out: observation.bytes_out,
            client_address: if self.record_client_addresses {
                observation
                    .client_address
                    .map(|address| address.to_string())
            } else {
                None
            },
            hostname: observation
                .hostname
                .or_else(|| http.as_ref().map(|value| value.hostname.clone())),
            method: http.as_ref().map(|value| value.method.clone()),
            path: http.as_ref().map(|value| {
                value
                    .path
                    .split('?')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(2048)
                    .collect()
            }),
            status: http.map(|value| value.status),
            termination,
        };
        let Ok(mut events) = self.pending_events.lock() else {
            return;
        };
        let Ok(mut last) = self.last_events.lock() else {
            return;
        };
        if events.contains_key(&observation.connection_id)
            || events.len() < self.definition.limits.max_connections as usize + 256
        {
            let previous = events.get(&observation.connection_id);
            if previous.is_none_or(|old| {
                old.state == "open"
                    && old.bytes_in <= event.bytes_in
                    && old.bytes_out <= event.bytes_out
            }) {
                if event.state == "open" {
                    last.insert(observation.connection_id, event.clone());
                } else {
                    last.remove(&observation.connection_id);
                }
                events.insert(observation.connection_id, event);
            }
        }
    }
    pub(super) fn finish_observation(&self, connection: u64, reason: &str) {
        let event = {
            let Ok(mut last) = self.last_events.lock() else {
                return;
            };
            last.remove(&connection)
        };
        if let Some(mut event) = event {
            event.state = "interrupted".into();
            event.updated_at_ms = now_ms();
            event.termination = Some(reason.into());
            if let Ok(mut events) = self.pending_events.lock() {
                events.insert(connection, event);
            }
        }
    }
    pub fn finish_observations(&self) {
        let ids = {
            let Ok(last) = self.last_events.lock() else {
                return;
            };
            last.keys().copied().collect::<Vec<_>>()
        };
        for id in ids {
            self.finish_observation(id, "cancelled");
        }
    }
    pub async fn flush_events(&self) {
        let events = {
            let Ok(mut pending) = self.pending_events.lock() else {
                return;
            };
            std::mem::take(&mut *pending)
        };
        for event in events.into_values() {
            if let Err(error) =
                firemage_queries::write_service_event(&self.db, &self.owner, &event).await
            {
                tracing::warn!(vm = event.vm_id.as_deref(), service_map = %self.id, %error, "service event write failed");
            }
        }
    }
    pub fn spawn_event_writer(
        self: &Arc<Self>,
        worker: std::sync::Weak<firemage_svcmap_worker::WorkerHandle>,
    ) {
        let session = self.clone();
        self.tasks.spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                tokio::select! {
                    _ = session.cancel.cancelled() => { session.revoke().await; session.finish_observations(); session.flush_events().await; break; }
                    _ = interval.tick() => {
                        if worker.upgrade().is_none_or(|worker| !worker.is_running()) {
                            session.revoke().await;
                            session.finish_observations();
                            session.flush_events().await;
                            break;
                        }
                        let vms = { let Ok(targets) = session.lock_state(&session.targets) else { continue }; targets.values().map(|target| target.vm_id.clone()).collect::<std::collections::BTreeSet<_>>() };
                        for vm in vms {
                            if let Err(error) = firemage_network::refresh_service_connections(&vm).await {
                                tracing::warn!(service_map = %session.id, vm = %vm, error = %format_args!("{error:#}"), "service network lease refresh failed");
                                session.revoke().await;
                                break;
                            }
                        }
                        session.flush_events().await;
                    },
                }
            }
        });
    }
}
