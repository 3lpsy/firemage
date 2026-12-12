use firemage_egress_proxy::{GrantFuture, SocksUdpGrants};
use std::sync::Arc;
use tokio::net::UdpSocket;

pub(crate) struct Grants;
impl SocksUdpGrants for Grants {
    fn set<'a>(
        &'a self,
        vm: &'a str,
        lease: &'a str,
        socket: Arc<UdpSocket>,
        guest_port: u16,
    ) -> GrantFuture<'a> {
        Box::pin(async move {
            let address = socket.local_addr()?;
            let family = if address.is_ipv6() {
                firemage_network_types::AddressFamily::Ipv6
            } else {
                firemage_network_types::AddressFamily::Ipv4
            };
            let socket_mark =
                firemage_runtime_svcmap::mark_udp_service(socket.as_ref(), address.is_ipv6())?;
            firemage_network::set_socks_udp_connection(
                vm,
                lease,
                firemage_network::ServiceConnectionGrant {
                    family,
                    transport: firemage_network::ServiceTransport::Udp,
                    gateway_port: address.port(),
                    guest_port,
                    socket_mark,
                },
            )
            .await
        })
    }
    fn revoke<'a>(&'a self, vm: &'a str, lease: &'a str) -> GrantFuture<'a> {
        Box::pin(firemage_network::revoke_socks_udp_connection(vm, lease))
    }
}
