use std::{
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

/// How long a read of the host's interface addresses is reused.
const REFRESH: Duration = Duration::from_secs(5);

static CACHE: Mutex<Option<(Instant, Option<Vec<IpAddr>>)>> = Mutex::new(None);

/// Whether `ip` is assigned to one of this host's interfaces. Connections to it would reach
/// host services from the host itself, so policy checks treat it as non-public.
pub fn is_host_address(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    let mut cache = CACHE.lock().unwrap_or_else(|poison| poison.into_inner());
    if cache
        .as_ref()
        .is_none_or(|(read, _)| read.elapsed() > REFRESH)
    {
        *cache = Some((Instant::now(), interface_addresses()));
    }
    cache.as_ref().is_none_or(|(_, addresses)| {
        addresses
            .as_ref()
            .is_none_or(|addresses| addresses.contains(&ip))
    })
}

fn interface_addresses() -> Option<Vec<IpAddr>> {
    let interfaces = nix::ifaddrs::getifaddrs().ok()?;
    Some(
        interfaces
            .filter_map(|interface| interface.address)
            .filter_map(|address| {
                address
                    .as_sockaddr_in()
                    .map(|v4| IpAddr::V4(v4.ip()))
                    .or_else(|| address.as_sockaddr_in6().map(|v6| IpAddr::V6(v6.ip())))
            })
            .map(|address| address.to_canonical())
            .collect(),
    )
}
