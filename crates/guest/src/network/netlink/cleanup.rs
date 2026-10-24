use super::{
    codec::{self, attribute, attributes, integer, value},
    socket::RouteSocket,
};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

impl RouteSocket {
    pub(in crate::network) fn clear(&mut self, index: u32) -> io::Result<()> {
        for (get, length, delete) in [
            (libc::RTM_GETROUTE, 12, libc::RTM_DELROUTE),
            (libc::RTM_GETADDR, 8, libc::RTM_DELADDR),
            (libc::RTM_GETNEIGH, 12, libc::RTM_DELNEIGH),
        ] {
            for message in self.dump(get, length)? {
                if let Some(payload) = deletion(delete, &message, index)? {
                    match self.change(delete, 0, &payload) {
                        Ok(()) => {}
                        Err(error)
                            if matches!(
                                error.raw_os_error(),
                                Some(libc::ENOENT | libc::ESRCH | libc::EADDRNOTAVAIL)
                            ) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) fn deletion(kind: u16, message: &[u8], index: u32) -> io::Result<Option<Vec<u8>>> {
    let minimum = if kind == libc::RTM_DELADDR { 8 } else { 12 };
    if message.len() < minimum {
        return Err(codec::invalid("short network dump entry"));
    }
    if !matches!(message[0] as i32, libc::AF_INET | libc::AF_INET6) {
        return Ok(None);
    }
    let attrs = attributes(&message[minimum..])?;
    if kind == libc::RTM_DELROUTE {
        let table = value(&attrs, 15)?
            .map(integer)
            .transpose()?
            .unwrap_or(message[4] as u32);
        let output = value(&attrs, 4)?.map(integer).transpose()?;
        if table != 254 || message[7] != 1 || output != Some(index) {
            return Ok(None);
        }
        if let Some(destination) = value(&attrs, 1)?
            && is_link_local(address(message[0], destination)?)
        {
            return Ok(None);
        }
        return Ok(Some(message.to_vec()));
    }
    if integer(&message[4..8])? != index {
        return Ok(None);
    }
    if kind == libc::RTM_DELADDR {
        if message[3] != 0 {
            return Ok(None);
        }
        let mut payload = message[..8].to_vec();
        for key in [1, 2] {
            if let Some(bytes) = value(&attrs, key)? {
                attribute(&mut payload, key, bytes);
            }
        }
        return Ok(Some(payload));
    }
    let destination =
        value(&attrs, 1)?.ok_or_else(|| codec::invalid("neighbor has no destination"))?;
    if is_link_local(address(message[0], destination)?) {
        return Ok(None);
    }
    let mut payload = message[..12].to_vec();
    attribute(&mut payload, 1, destination);
    Ok(Some(payload))
}

fn address(family: u8, bytes: &[u8]) -> io::Result<IpAddr> {
    if family as i32 == libc::AF_INET {
        Ok(Ipv4Addr::from(
            <[u8; 4]>::try_from(bytes).map_err(|_| codec::invalid("invalid IPv4 dump address"))?,
        )
        .into())
    } else {
        Ok(Ipv6Addr::from(
            <[u8; 16]>::try_from(bytes).map_err(|_| codec::invalid("invalid IPv6 dump address"))?,
        )
        .into())
    }
}

fn is_link_local(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}
