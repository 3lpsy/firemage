use super::*;
use std::net::Ipv4Addr;

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// A one-socket pool over every unprivileged port. The pool binds a free port itself: its plain
/// bind cannot share a port the test holds, and one the test released could go to another job.
fn pool() -> UdpPortPool {
    UdpPortPool::new(1024, u16::MAX, 1).unwrap()
}

#[tokio::test]
async fn startup_hold_and_retired_capacity_prevent_early_port_reuse() {
    let mut pool = pool();
    assert!(pool.allocate(LOOPBACK).is_err());
    Arc::get_mut(&mut pool.0).unwrap().ready = Instant::now();
    let lease = pool.allocate(LOOPBACK).unwrap();
    let in_flight = lease.socket();
    let address = in_flight.local_addr().unwrap();
    let retired = Arc::downgrade(&in_flight);
    assert!(pool.allocate(LOOPBACK).is_err());
    drop(lease);
    assert!(pool.allocate(LOOPBACK).is_err());
    assert!(std::net::UdpSocket::bind(address).is_err());
    pool.0.state.lock().unwrap().retired[0].0 = Instant::now();
    assert!(
        pool.allocate(LOOPBACK).is_err(),
        "a stale task still owns the socket"
    );
    drop(in_flight);
    let _replacement = pool.allocate(LOOPBACK).unwrap();
    assert!(
        retired.upgrade().is_none(),
        "the retired socket stayed open"
    );
}

#[tokio::test]
async fn pending_reservations_share_capacity_with_bound_and_retiring_sockets() {
    let mut pool = pool();
    Arc::get_mut(&mut pool.0).unwrap().ready = Instant::now();
    let pending = pool.reserve().unwrap();
    assert!(pool.reserve().is_err());
    drop(pending);
    let pending = pool.reserve().unwrap();
    let lease = pending.bind(LOOPBACK).unwrap();
    assert!(pool.reserve().is_err());
    drop(lease);
    assert!(pool.reserve().is_err());
}
