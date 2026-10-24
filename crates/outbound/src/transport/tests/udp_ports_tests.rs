use super::*;

#[tokio::test]
async fn startup_hold_and_retired_capacity_prevent_early_port_reuse() {
    let reservation = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = reservation.local_addr().unwrap();
    let mut pool = UdpPortPool::new(address.port(), address.port(), 1).unwrap();
    assert!(pool.allocate(address.ip()).is_err());
    Arc::get_mut(&mut pool.0).unwrap().ready = Instant::now();
    drop(reservation);
    let lease = pool.allocate(address.ip()).unwrap();
    let in_flight = lease.socket();
    assert!(pool.allocate(address.ip()).is_err());
    drop(lease);
    assert!(pool.allocate(address.ip()).is_err());
    assert!(std::net::UdpSocket::bind(address).is_err());
    pool.0.state.lock().unwrap().retired[0].0 = Instant::now();
    assert!(
        pool.allocate(address.ip()).is_err(),
        "a stale task still owns the socket"
    );
    drop(in_flight);
    let replacement = pool.allocate(address.ip()).unwrap();
    assert_eq!(replacement.socket().local_addr().unwrap(), address);
}

#[tokio::test]
async fn pending_reservations_share_capacity_with_bound_and_retiring_sockets() {
    let reservation = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = reservation.local_addr().unwrap();
    drop(reservation);
    let mut pool = UdpPortPool::new(address.port(), address.port(), 1).unwrap();
    Arc::get_mut(&mut pool.0).unwrap().ready = Instant::now();
    let pending = pool.reserve().unwrap();
    assert!(pool.reserve().is_err());
    drop(pending);
    let pending = pool.reserve().unwrap();
    let lease = pending.bind(address.ip()).unwrap();
    assert!(pool.reserve().is_err());
    drop(lease);
    assert!(pool.reserve().is_err());
}
