use socket2::{Domain, Socket, Type};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// A 127.0.0.1 TCP port, held as `reserve_address` holds it.
pub fn reserve_port() -> u16 {
    reserve_address(Ipv4Addr::LOCALHOST).port()
}

/// A TCP address on `ip` held until the process exits by a bound, non-listening SO_REUSEADDR
/// socket: outbound connections and port-0 binds skip it, yet a SO_REUSEADDR listener binds it.
pub fn reserve_address(ip: impl Into<IpAddr>) -> SocketAddr {
    let address = SocketAddr::new(ip.into(), 0);
    let socket =
        Socket::new(Domain::for_address(address), Type::STREAM, None).expect("reservation socket");
    socket.set_reuse_address(true).expect("SO_REUSEADDR");
    socket.bind(&address.into()).expect("bind a reservation");
    let address = socket
        .local_addr()
        .ok()
        .and_then(|address| address.as_socket())
        .expect("bound address");
    // Closing it would hand the port back before the code under test binds it.
    std::mem::forget(socket);
    address
}
