use super::{resources::UdpResources, routing};
use anyhow::{Result, ensure};
use firemage_egress_policy::EgressPolicy;
use firemage_outbound::transport::{SocksUdpAssociation, Target, UdpPortLease};
use firemage_request_signing::SecretResolver;
use firemage_socks_protocol::{Address, MAX_DATAGRAM_BYTES};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
};
use tokio::{
    net::{TcpStream, UdpSocket},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub(super) struct Packet {
    pub bytes: Vec<u8>,
    _global: OwnedSemaphorePermit,
    _local: OwnedSemaphorePermit,
}
impl Packet {
    pub fn new(bytes: &[u8], global: &Arc<Semaphore>, local: &Arc<Semaphore>) -> Result<Self> {
        Ok(Self {
            _global: global.clone().try_acquire_owned()?,
            _local: local.clone().try_acquire_owned()?,
            bytes: bytes.to_vec(),
        })
    }
}
pub(super) struct Response {
    pub flow: u64,
    pub destination: Address,
    pub packet: Packet,
}

pub(super) enum Transport {
    Direct(Arc<UdpSocket>),
    Proxy(SocksUdpAssociation),
}
pub(super) struct Flow {
    transport: Transport,
    destination: Address,
    _lease: UdpPortLease,
    credential_lease: Option<firemage_outbound::CredentialLease>,
}
impl Flow {
    /// Reserving a child port bounds pending DNS and proxy negotiation along with active flows.
    pub async fn open(
        policy: &EgressPolicy,
        index: usize,
        address: &Address,
        resources: &UdpResources,
        secrets: &dyn SecretResolver,
    ) -> Result<Self> {
        let reservation = resources.children.reserve()?;
        tokio::time::timeout(Duration::from_secs(10), async {
            let target = routing::target(policy, index, address).await?;
            let selected = target
                .candidates()
                .first()
                .ok_or_else(|| anyhow::anyhow!("SOCKS UDP destination unavailable"))?;
            let destination = match selected {
                Target::Address(address) => Address::Ip(*address),
                Target::Name(host, port) => Address::Domain {
                    host: host.clone(),
                    port: *port,
                },
            };
            let proxy = policy.socks[index]
                .upstream
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("SOCKS route unavailable"))?
                .resolved_proxy()?;
            if let Some(proxy) = proxy {
                let options = proxy
                    .udp
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("SOCKS upstream UDP disabled"))?;
                let url = url::Url::parse(&proxy.url)?;
                ensure!(url.scheme() == "socks5", "UDP requires SOCKS5 upstream");
                let host = url
                    .host_str()
                    .ok_or_else(|| anyhow::anyhow!("SOCKS upstream host missing"))?
                    .trim_matches(['[', ']']);
                let negotiated = async {
                    let control = TcpStream::connect((host, url.port().unwrap_or(1080))).await?;
                    let lease = reservation.bind(control.local_addr()?.ip())?;
                    let credentials =
                        firemage_outbound::resolve_proxy_credentials(proxy, secrets).await?;
                    let association = SocksUdpAssociation::negotiate(
                        control,
                        lease.socket(),
                        credentials
                            .username
                            .as_deref()
                            .zip(credentials.password.as_deref()),
                        &options.approved_relays,
                        Instant::now() + Duration::from_secs(10),
                    )
                    .await?;
                    Ok::<_, anyhow::Error>((association, lease, credentials.lease))
                }
                .await;
                if let Some(connection) = &policy.socks[index].connection
                    && let firemage_wire::OutboundRoute::Proxy { proxy: id } = &connection.route
                {
                    resources.checks.record(id, proxy, negotiated.is_ok());
                }
                let (association, lease, credential_lease) = negotiated?;
                Ok(Self {
                    transport: Transport::Proxy(association),
                    destination,
                    _lease: lease,
                    credential_lease,
                })
            } else {
                let Address::Ip(destination_address) = &destination else {
                    anyhow::bail!("direct UDP requires server DNS");
                };
                let bind = if destination_address.is_ipv4() {
                    IpAddr::V4(Ipv4Addr::UNSPECIFIED)
                } else {
                    IpAddr::V6(Ipv6Addr::UNSPECIFIED)
                };
                let lease = reservation.bind(bind)?;
                let socket = lease.socket();
                socket.connect(destination_address).await?;
                Ok(Self {
                    transport: Transport::Direct(socket),
                    destination,
                    _lease: lease,
                    credential_lease: None,
                })
            }
        })
        .await?
    }

    pub async fn run(
        self,
        id: u64,
        mut input: mpsc::Receiver<Packet>,
        responses: mpsc::Sender<Response>,
        resources: Arc<UdpResources>,
        queue: Arc<Semaphore>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let mut buffer = vec![0; MAX_DATAGRAM_BYTES + 1];
        let expires = Instant::now() + Duration::from_secs(60);
        loop {
            let receive = async {
                match &self.transport {
                    Transport::Direct(socket) => {
                        let size = socket.recv(&mut buffer).await?;
                        ensure!(size <= MAX_DATAGRAM_BYTES, "oversized UDP reply");
                        Ok((self.destination.clone(), buffer[..size].to_vec()))
                    }
                    Transport::Proxy(proxy) => proxy.receive().await,
                }
            };
            tokio::select! {
                biased;
                _=cancel.cancelled()=>return Ok(()),
                _=async {match &self.credential_lease {Some(lease)=>lease.revoked().await,None=>std::future::pending().await}}=>anyhow::bail!("SOCKS proxy credentials revoked"),
                _=tokio::time::sleep_until(expires)=>return Ok(()),
                packet=input.recv()=>{
                    let Some(packet)=packet else{return Ok(());};
                    if let Some(lease)=&self.credential_lease {lease.ensure_current().await?;}
                    match &self.transport {
                        Transport::Direct(socket)=>{socket.send(&packet.bytes).await?;},
                        Transport::Proxy(proxy)=>proxy.send(&self.destination,&packet.bytes).await?,
                    }
                },
                result=receive=>{
                    let (source,bytes)=result?;
                    if let Some(lease)=&self.credential_lease {lease.ensure_current().await?;}
                    let admitted=match (&self.destination,&source){
                        (Address::Ip(expected),Address::Ip(actual))=>expected==actual,
                        (Address::Domain{host,port},Address::Domain{host:actual,port:actual_port})=>port==actual_port && host.eq_ignore_ascii_case(actual),
                        (Address::Domain{port,..},Address::Ip(actual))=>*port==actual.port(),
                        _=>false,
                    };
                    if !admitted{continue;}
                    // A delegated-name child owns exactly one destination, even when its relay replies with an IP.
                    if let Ok(packet)=Packet::new(&bytes,&resources.packets,&queue){
                        let _=responses.try_send(Response{flow:id,destination:self.destination.clone(),packet});
                    }
                }
            }
        }
    }
}
