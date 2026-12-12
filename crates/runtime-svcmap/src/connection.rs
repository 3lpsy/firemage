#![allow(unsafe_code)]
use super::{
    broker::{close_lease, failure, now_ms},
    state::{Context, Lease, Session},
};
use std::{
    io,
    net::{SocketAddr, TcpStream},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::atomic::Ordering,
};

impl Session {
    pub(super) async fn connect_stream(
        &self,
        route: &str,
        generation: u64,
        connection: u64,
    ) -> io::Result<TcpStream> {
        let map_permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(failure)
            .inspect_err(|error| log_failure("map_capacity", error))?;
        let host_permit = self
            .host_permits
            .clone()
            .try_acquire_owned()
            .map_err(failure)
            .inspect_err(|error| log_failure("host_capacity", error))?;
        let target = self
            .target(route, generation)
            .await
            .inspect_err(|error| log_failure("target", error))?;
        tracing::Span::current().record("vm", &target.vm_id);
        let _activity = target.tasks.token();
        if target.cancel.is_cancelled() {
            log_failure("target_cancelled", &failure("service target was revoked"));
            return Err(failure("service target was revoked"));
        }
        if self.lock_state(&self.leases)?.contains_key(&connection) {
            log_failure("duplicate_lease", &failure("duplicate service connection"));
            return Err(failure("duplicate service connection"));
        }
        let socket = if target.address.is_ipv6() {
            tokio::net::TcpSocket::new_v6().inspect_err(|error| log_failure("socket", error))?
        } else {
            tokio::net::TcpSocket::new_v4().inspect_err(|error| log_failure("socket", error))?
        };
        if target.address.is_ipv6() {
            super::sockets::set_ipv6_only(&socket)
                .inspect_err(|error| log_failure("socket_family", error))?;
        }
        socket
            .bind(SocketAddr::new(target.gateway, 0))
            .inspect_err(|error| log_failure("bind", error))?;
        let port = socket
            .local_addr()
            .inspect_err(|error| log_failure("socket_address", error))?
            .port();
        let retained = unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
        if retained < 0 {
            let error = io::Error::last_os_error();
            log_failure("duplicate_socket", &error);
            return Err(error);
        }
        let retained = unsafe { OwnedFd::from_raw_fd(retained) };
        let id = uuid::Uuid::new_v4().to_string();
        let retained =
            super::pending::PendingGrant::new(target.vm_id.clone(), id.clone(), retained)
                .with_permits(vec![map_permit, host_permit]);
        firemage_network::grant_service_connection(
            &target.vm_id,
            &id,
            firemage_network::ServiceConnectionGrant {
                family: firemage_wire::AddressFamily::of(target.address),
                transport: firemage_network::ServiceTransport::Tcp,
                socket_mark: 0,
                gateway_port: port,
                guest_port: target.port,
            },
        )
        .await
        .map_err(failure)
        .inspect_err(|error| log_failure("network_grant", error))?;
        tracing::debug!(
            stage = "network_granted",
            "service connection stage completed"
        );
        let result = tokio::select! {
            _ = target.cancel.cancelled() => {
                log_failure("connect_cancelled", &failure("service target was revoked"));
                return Err(failure("service target was revoked"));
            },
            result = tokio::time::timeout(
                std::time::Duration::from_secs(u64::from(self.definition.limits.connect_timeout_secs)),
                socket.connect(SocketAddr::new(target.address, target.port)),
            ) => result,
        };
        let stream = match connection_result(result) {
            Ok(stream) => stream,
            Err(error) => {
                drop(retained);
                return Err(error);
            }
        };
        if self
            .target(route, generation)
            .await
            .inspect_err(|error| log_failure("target_recheck", error))
            .is_err()
            || target.cancel.is_cancelled()
        {
            log_failure(
                "target_recheck",
                &failure("service route changed during connection"),
            );
            return Err(failure("service route changed during connection"));
        }
        let stream = stream
            .into_std()
            .inspect_err(|error| log_failure("socket_conversion", error))?;
        let context = Context {
            id,
            route_id: route.into(),
            target,
            started_at_ms: now_ms(),
        };
        {
            let targets = self.lock_state(&self.targets)?;
            let current = targets
                .get(route)
                .is_some_and(|current| current.is_same_instance(&context.target));
            let mut leases = self.lock_state(&self.leases)?;
            if self.active.load(Ordering::Acquire)
                && current
                && !context.target.cancel.is_cancelled()
                && !self
                    .lock_state(&self.blocked_vms)?
                    .contains(&context.target.vm_id)
                && !leases.contains_key(&connection)
            {
                let (socket, permits) = retained.take()?;
                leases.insert(
                    connection,
                    Lease {
                        context,
                        socket,
                        _permits: permits,
                    },
                );
                tracing::debug!(
                    stage = "lease_admitted",
                    "service connection stage completed"
                );
                return Ok(stream);
            }
        }
        let (socket, permits) = retained.take()?;
        close_lease(Lease {
            context,
            socket,
            _permits: permits,
        })
        .await;
        log_failure("lease_admission", &failure("service route is inactive"));
        Err(failure("service route is inactive"))
    }
}

fn log_failure(stage: &'static str, error: &io::Error) {
    tracing::debug!(stage, kind = ?error.kind(), errno = error.raw_os_error(),
        error = %format_args!("{error:#}"), "service connection failed");
}

// Preserve generic client errors while retaining the actual connect failure for diagnostics.
fn connection_result<T>(
    result: Result<io::Result<T>, tokio::time::error::Elapsed>,
) -> io::Result<T> {
    match result {
        Ok(Ok(stream)) => {
            tracing::debug!(
                stage = "backend_connected",
                "service connection stage completed"
            );
            Ok(stream)
        }
        Ok(Err(error)) => {
            log_failure("backend_connect", &error);
            Err(failure("service guest connection failed"))
        }
        Err(error) => {
            log_failure(
                "backend_connect",
                &io::Error::new(io::ErrorKind::TimedOut, error),
            );
            Err(failure("service guest connection failed"))
        }
    }
}

#[cfg(test)]
mod tests;
