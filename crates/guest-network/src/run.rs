#![allow(unsafe_code)]
use super::{
    config, hosts,
    netlink::{self, RouteSocket},
    sysctl,
};
use std::{ffi::CString, io, path::Path};

pub fn run(path: &Path) -> io::Result<()> {
    let setup = config::read(path)?;
    if unsafe { libc::geteuid() } != 0 {
        return Err(io::Error::other("network setup requires guest root"));
    }
    let identity = setup.ensure_valid().map_err(io::Error::other)?;
    let mac = firemage_network_types::ensure_mac(&setup.gateway_mac).map_err(io::Error::other)?;
    let interface = CString::new(setup.interface.as_bytes()).map_err(io::Error::other)?;
    let index = unsafe { libc::if_nametoindex(interface.as_ptr()) };
    if index == 0 {
        return Err(io::Error::other(format!(
            "find eth0: {}",
            io::Error::last_os_error()
        )));
    }
    let ipv6 = identity.for_ipv6(true).is_some();
    let controls = Path::new("/proc/sys/net/ipv6/conf");
    if ipv6 {
        sysctl::ensure_ipv6(controls)?;
    }
    let hosts_path = Path::new("/etc/hosts");
    let hosts_content = hosts::read(hosts_path, identity.primary().gateway())?;
    let mut socket = RouteSocket::open()?;
    socket.change(libc::RTM_NEWLINK, 0, &netlink::link(index, false))?;
    if ipv6 {
        sysctl::configure(controls)?;
    }
    socket.clear(index)?;
    for address in &setup.addresses {
        socket.replace(libc::RTM_NEWADDR, &netlink::address(index, address))?;
    }
    socket.change(libc::RTM_NEWLINK, 0, &netlink::link(index, true))?;
    for address in &setup.addresses {
        socket.replace(libc::RTM_NEWROUTE, &netlink::gateway_route(index, address))?;
        if let Some(route) = netlink::allocation_route(index, address) {
            socket.replace(libc::RTM_NEWROUTE, &route)?;
        }
        socket.replace(
            libc::RTM_NEWNEIGH,
            &netlink::neighbor(index, address.gateway, &mac),
        )?;
        socket.replace(libc::RTM_NEWROUTE, &netlink::default_route(index, address))?;
    }
    hosts::write(hosts_path, &hosts_content)
}
