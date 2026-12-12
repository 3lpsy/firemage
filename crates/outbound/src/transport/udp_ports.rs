use anyhow::{Result, ensure};
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{net::UdpSocket, time::Instant};

pub const UDP_QUARANTINE: Duration = Duration::from_secs(120);

struct State {
    active: HashSet<SocketAddr>,
    pending: usize,
    retired: Vec<(Instant, Arc<UdpSocket>)>,
}

struct Pool {
    first: u16,
    last: u16,
    capacity: usize,
    ready: Instant,
    state: Mutex<State>,
}

impl Pool {
    fn state(&self) -> Result<MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| anyhow::anyhow!("UDP port pool unavailable"))
    }
}

/// Bounds active and retiring sockets together. A new daemon holds the range for two minutes.
#[derive(Clone)]
pub struct UdpPortPool(Arc<Pool>);

impl UdpPortPool {
    pub fn new(first: u16, last: u16, capacity: usize) -> Result<Self> {
        ensure!(
            first >= 1024 && first <= last,
            "invalid SOCKS UDP port range"
        );
        ensure!(
            capacity > 0 && capacity <= usize::from(last - first) + 1,
            "invalid SOCKS UDP port capacity"
        );
        Ok(Self(Arc::new(Pool {
            first,
            last,
            capacity,
            ready: Instant::now() + UDP_QUARANTINE,
            state: Mutex::new(State {
                active: HashSet::new(),
                pending: 0,
                retired: Vec::new(),
            }),
        })))
    }

    pub fn startup_hold_remaining(&self) -> Duration {
        self.0.ready.saturating_duration_since(Instant::now())
    }

    /// Reserve global descriptor capacity before DNS or upstream negotiation.
    pub fn reserve(&self) -> Result<UdpPortReservation> {
        let now = Instant::now();
        ensure!(
            now >= self.0.ready,
            "SOCKS UDP startup quarantine is active"
        );
        let mut state = self.0.state()?;
        state
            .retired
            .retain(|(until, socket)| *until > now || Arc::strong_count(socket) > 1);
        ensure!(
            state.active.len() + state.retired.len() + state.pending < self.0.capacity,
            "SOCKS UDP port capacity exhausted"
        );
        state.pending += 1;
        Ok(UdpPortReservation {
            pool: self.0.clone(),
            pending: true,
        })
    }
    pub fn allocate(&self, bind: IpAddr) -> Result<UdpPortLease> {
        self.reserve()?.bind(bind)
    }
}

pub struct UdpPortReservation {
    pool: Arc<Pool>,
    pending: bool,
}
impl UdpPortReservation {
    pub fn bind(mut self, bind: IpAddr) -> Result<UdpPortLease> {
        ensure!(!bind.is_multicast(), "invalid SOCKS UDP bind address");
        let mut state = self.pool.state()?;
        for port in self.pool.first..=self.pool.last {
            let address = SocketAddr::new(bind, port);
            if state.active.contains(&address) {
                continue;
            }
            let socket = match std::net::UdpSocket::bind(address) {
                Ok(socket) => socket,
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
                Err(error) => return Err(error.into()),
            };
            socket.set_nonblocking(true)?;
            let socket = Arc::new(UdpSocket::from_std(socket)?);
            state.pending -= 1;
            self.pending = false;
            state.active.insert(address);
            return Ok(UdpPortLease {
                socket,
                address,
                pool: self.pool.clone(),
            });
        }
        anyhow::bail!("SOCKS UDP port range exhausted")
    }
}
impl Drop for UdpPortReservation {
    fn drop(&mut self) {
        if self.pending {
            let mut state = self
                .pool
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.pending = state.pending.saturating_sub(1);
        }
    }
}

/// Dropping a lease retires its binding; callers must revoke grants before releasing it.
pub struct UdpPortLease {
    socket: Arc<UdpSocket>,
    address: SocketAddr,
    pool: Arc<Pool>,
}

impl UdpPortLease {
    pub fn socket(&self) -> Arc<UdpSocket> {
        self.socket.clone()
    }
}

impl Drop for UdpPortLease {
    fn drop(&mut self) {
        let mut state = self
            .pool
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.active.remove(&self.address);
        state
            .retired
            .push((Instant::now() + UDP_QUARANTINE, self.socket.clone()));
    }
}

#[cfg(test)]
mod tests;
