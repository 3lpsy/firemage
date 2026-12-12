use super::state::{Session, Target};
use std::{io, net::SocketAddr, sync::atomic::Ordering};
use tokio::net::UdpSocket;

// Serialize the final nonblocking send with route revocation; readiness waits hold no locks.
pub(super) async fn send(
    session: &Session,
    target: &Target,
    socket: &UdpSocket,
    bytes: &[u8],
    destination: Option<SocketAddr>,
) -> io::Result<usize> {
    loop {
        tokio::select! {
            _ = target.cancel.cancelled() => return Err(io::ErrorKind::Interrupted.into()),
            _ = session.cancel.cancelled() => return Err(io::ErrorKind::Interrupted.into()),
            ready = socket.writable() => ready?,
        }
        let targets = session.lock_state(&session.targets)?;
        let blocked = session.lock_state(&session.blocked_vms)?;
        let current = session
            .definition
            .routes
            .first()
            .and_then(|route| targets.get(&route.id));
        if blocked.contains(&target.vm_id)
            || !session.active.load(Ordering::Acquire)
            || target.cancel.is_cancelled()
            || current.is_none_or(|current| !current.is_same_instance(target))
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let sent = match destination {
            Some(address) => socket.try_send_to(bytes, address),
            None => socket.try_send(bytes),
        };
        match sent {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests;
