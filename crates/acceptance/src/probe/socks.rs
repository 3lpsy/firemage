//! Synchronous SOCKS5 TCP CONNECT and UDP ASSOCIATE guest probes.

use super::dispatch::text;
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, UdpSocket},
    time::Duration,
};

const PAYLOAD: &[u8] = b"\x00\xffsocks5-probe\x01";

/// `fm-probe socks5-tcp PROXY TARGET [--denied]`
pub fn tcp(arguments: &[String]) -> Result<String, String> {
    let (proxy, target, denied) = parse_args(arguments)?;
    let mut stream = connect_and_greet(proxy)?;
    send_request(&mut stream, 1, target)?;
    let (code, _) = read_reply(&mut stream)?;
    if denied {
        if code == 0 {
            return Err(format!("socks5 tcp {target} succeeded despite --denied"));
        }
        return Ok(format!("socks5 tcp {target} denied ({code})"));
    }
    if code != 0 {
        return Err(format!("socks5 tcp {target} failed with reply {code}"));
    }
    stream.write_all(PAYLOAD).map_err(text)?;
    stream.shutdown(Shutdown::Write).map_err(text)?;
    let mut echoed = Vec::new();
    stream.take(4096).read_to_end(&mut echoed).map_err(text)?;
    if echoed != PAYLOAD {
        return Err(format!("socks5 tcp echoed {echoed:?}"));
    }
    Ok(format!("socks5 tcp {target} echoed {} bytes", echoed.len()))
}

/// `fm-probe socks5-udp PROXY TARGET [--denied]`
pub fn udp(arguments: &[String]) -> Result<String, String> {
    let (proxy, target, denied) = parse_args(arguments)?;
    let mut control = connect_and_greet(proxy)?;
    let zero = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
    send_request(&mut control, 3, zero)?;
    let (code, relay) = read_reply(&mut control)?;
    if code != 0 {
        return if denied {
            Ok(format!("socks5 udp {target} associate denied ({code})"))
        } else {
            Err(format!("socks5 udp associate failed with reply {code}"))
        };
    }
    let relay = if relay.ip().is_unspecified() {
        SocketAddr::new(proxy.ip(), relay.port())
    } else {
        relay
    };
    let bind = if relay.is_ipv6() {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)
    } else {
        zero
    };
    let socket = UdpSocket::bind(bind).map_err(text)?;
    socket
        .set_read_timeout(Some(Duration::from_secs(if denied { 2 } else { 5 })))
        .map_err(text)?;
    let mut packet = vec![0, 0, 0];
    encode_address(&mut packet, target);
    packet.extend_from_slice(PAYLOAD);
    socket.send_to(&packet, relay).map_err(text)?;
    let mut reply = [0u8; 2048];
    match socket.recv_from(&mut reply) {
        Err(_) if denied => Ok(format!("socks5 udp {target} dropped")),
        Err(error) => Err(format!("socks5 udp {target} recv: {error}")),
        Ok((length, _)) if denied => Err(format!(
            "socks5 udp {target} returned {length} bytes despite --denied"
        )),
        Ok((length, _)) => {
            let body = decode_udp_payload(&reply[..length])?;
            if body != PAYLOAD {
                return Err(format!("socks5 udp echoed {body:?}"));
            }
            Ok(format!("socks5 udp {target} echoed {} bytes", body.len()))
        }
    }
}

fn parse_args(arguments: &[String]) -> Result<(SocketAddr, SocketAddr, bool), String> {
    let (proxy, target, denied) = match arguments {
        [proxy, target] => (proxy, target, false),
        [proxy, target, flag] if flag == "--denied" => (proxy, target, true),
        _ => return Err("usage: PROXY TARGET [--denied]".into()),
    };
    Ok((
        proxy.parse().map_err(text)?,
        target.parse().map_err(text)?,
        denied,
    ))
}

fn connect_and_greet(proxy: SocketAddr) -> Result<TcpStream, String> {
    let mut stream = TcpStream::connect_timeout(&proxy, Duration::from_secs(5)).map_err(text)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(text)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(text)?;
    stream.write_all(&[5, 1, 0]).map_err(text)?;
    let mut greeting = [0u8; 2];
    stream.read_exact(&mut greeting).map_err(text)?;
    if greeting != [5, 0] {
        return Err(format!("unexpected socks5 greeting reply {greeting:?}"));
    }
    Ok(stream)
}

fn send_request(stream: &mut TcpStream, command: u8, target: SocketAddr) -> Result<(), String> {
    let mut request = vec![5, command, 0];
    encode_address(&mut request, target);
    stream.write_all(&request).map_err(text)
}

fn read_reply(stream: &mut TcpStream) -> Result<(u8, SocketAddr), String> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).map_err(text)?;
    if header[0] != 5 {
        return Err(format!("invalid socks5 version {}", header[0]));
    }
    let ip = match header[3] {
        1 => {
            let mut bytes = [0u8; 4];
            stream.read_exact(&mut bytes).map_err(text)?;
            IpAddr::V4(Ipv4Addr::from(bytes))
        }
        4 => {
            let mut bytes = [0u8; 16];
            stream.read_exact(&mut bytes).map_err(text)?;
            IpAddr::V6(Ipv6Addr::from(bytes))
        }
        3 => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).map_err(text)?;
            let mut domain = vec![0u8; usize::from(length[0])];
            stream.read_exact(&mut domain).map_err(text)?;
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        }
        other => return Err(format!("unsupported socks5 atyp {other}")),
    };
    let mut port = [0u8; 2];
    stream.read_exact(&mut port).map_err(text)?;
    Ok((header[1], SocketAddr::new(ip, u16::from_be_bytes(port))))
}

fn encode_address(out: &mut Vec<u8>, target: SocketAddr) {
    match target {
        SocketAddr::V4(address) => {
            out.push(1);
            out.extend_from_slice(&address.ip().octets());
            out.extend_from_slice(&address.port().to_be_bytes());
        }
        SocketAddr::V6(address) => {
            out.push(4);
            out.extend_from_slice(&address.ip().octets());
            out.extend_from_slice(&address.port().to_be_bytes());
        }
    }
}

fn decode_udp_payload(datagram: &[u8]) -> Result<&[u8], String> {
    if datagram.len() < 4 || datagram[0..3] != [0, 0, 0] {
        return Err("invalid socks5 udp header".into());
    }
    let header_len = match datagram[3] {
        1 => 4 + 4 + 2,
        4 => 4 + 16 + 2,
        3 => 4 + 1 + usize::from(*datagram.get(4).ok_or("truncated domain")?) + 2,
        other => return Err(format!("unsupported socks5 udp atyp {other}")),
    };
    datagram
        .get(header_len..)
        .ok_or_else(|| "truncated socks5 udp datagram".into())
}
