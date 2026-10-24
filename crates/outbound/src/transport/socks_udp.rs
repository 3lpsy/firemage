use anyhow::{Result, ensure};
use firemage_socks_protocol::{
    Address, Command, MAX_DATAGRAM_BYTES, client_handshake, decode_datagram, encode_datagram,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};
use tokio::{
    net::{TcpStream, UdpSocket},
    time::{Instant, timeout_at},
};

/// One upstream association. The caller owns destination authorization, budgets and port retirement.
pub struct SocksUdpAssociation {
    control: TcpStream,
    socket: Arc<UdpSocket>,
    relay: SocketAddr,
}

impl SocksUdpAssociation {
    /// Uses preallocated sockets so admission and quarantine remain under the VM manager's control.
    pub async fn negotiate(
        mut control: TcpStream,
        socket: Arc<UdpSocket>,
        credentials: Option<(&str, &str)>,
        approved_relays: &[ipnet::IpNet],
        deadline: Instant,
    ) -> Result<Self> {
        timeout_at(deadline, async {
            ensure!(
                approved_relays.len() <= 64,
                "too many approved SOCKS5 relay addresses"
            );
            let peer = control.peer_addr()?;
            let local = control.local_addr()?;
            let udp_local = socket.local_addr()?;
            ensure!(
                local.is_ipv4() == udp_local.is_ipv4(),
                "SOCKS5 socket families differ"
            );
            ensure!(
                udp_local.ip().is_unspecified() || udp_local.ip() == local.ip(),
                "SOCKS5 UDP socket must use the control connection's local address"
            );
            let requested = Address::Ip(SocketAddr::new(local.ip(), udp_local.port()));
            let advertised =
                client_handshake(&mut control, Command::UdpAssociate, &requested, credentials)
                    .await?;
            let relay = select_relay(&advertised, peer.ip(), approved_relays).await?;
            ensure!(
                relay.is_ipv4() == udp_local.is_ipv4(),
                "SOCKS5 relay family differs"
            );
            socket.connect(relay).await?;
            Ok(Self {
                control,
                socket,
                relay,
            })
        })
        .await
        .map_err(|_| anyhow::anyhow!("SOCKS5 UDP negotiation timed out"))?
    }

    pub fn relay(&self) -> SocketAddr {
        self.relay
    }

    /// Closing or sending unexpected data on the TCP control channel ends the association.
    pub async fn control_ended(&self) -> Result<()> {
        ensure!(
            self.control.peek(&mut [0; 1]).await? == 0,
            "unexpected SOCKS5 UDP control data"
        );
        Ok(())
    }

    pub async fn send(&self, destination: &Address, payload: &[u8]) -> Result<()> {
        let packet = encode_datagram(destination, payload)?;
        tokio::select! {
            biased;
            ended = self.control_ended() => { ended?; anyhow::bail!("SOCKS5 UDP control closed") }
            sent = self.socket.send(&packet) => {
                ensure!(sent? == packet.len(), "short SOCKS5 UDP send");
                Ok(())
            }
        }
    }

    /// The connected socket admits only the pinned relay. The caller checks the returned destination.
    pub async fn receive(&self) -> Result<(Address, Vec<u8>)> {
        let mut packet = vec![0; MAX_DATAGRAM_BYTES + 1];
        let length = tokio::select! {
            biased;
            ended = self.control_ended() => { ended?; anyhow::bail!("SOCKS5 UDP control closed") }
            length = self.socket.recv(&mut packet) => length?,
        };
        let (address, payload) = decode_datagram(&packet[..length])?;
        Ok((address, payload.to_vec()))
    }

    /// Returns both bound sockets for caller-managed quarantine after revocation.
    pub fn into_sockets(self) -> (TcpStream, Arc<UdpSocket>) {
        (self.control, self.socket)
    }
}

#[cfg(test)]
#[path = "tests/socks_udp_tests.rs"]
mod tests;

async fn select_relay(
    address: &Address,
    peer: IpAddr,
    approved: &[ipnet::IpNet],
) -> Result<SocketAddr> {
    ensure!(address.port() != 0, "SOCKS5 UDP relay port is zero");
    let candidates = match address {
        Address::Ip(address) => vec![if address.ip().is_unspecified() {
            SocketAddr::new(peer, address.port())
        } else {
            *address
        }],
        Address::Domain { host, port } => {
            let addresses: Vec<_> = tokio::net::lookup_host((host.as_str(), *port))
                .await?
                .take(17)
                .collect();
            ensure!(addresses.len() <= 16, "too many SOCKS5 UDP relay addresses");
            addresses
        }
    };
    candidates
        .into_iter()
        .find(|address| {
            let ip = address.ip().to_canonical();
            !ip.is_unspecified()
                && !ip.is_multicast()
                && (ip == peer.to_canonical()
                    || approved.iter().any(|allowed| allowed.contains(&ip)))
        })
        .ok_or_else(|| anyhow::anyhow!("SOCKS5 UDP relay is not approved"))
}
