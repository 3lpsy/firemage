use anyhow::{Result, ensure};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::io::{AsyncRead, AsyncReadExt};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Address {
    Ip(SocketAddr),
    Domain { host: String, port: u16 },
}

impl Address {
    pub fn port(&self) -> u16 {
        match self {
            Self::Ip(address) => address.port(),
            Self::Domain { port, .. } => *port,
        }
    }

    pub fn encode(&self, bytes: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::Ip(address) => match address.ip() {
                IpAddr::V4(ip) => {
                    bytes.push(1);
                    bytes.extend(ip.octets());
                }
                IpAddr::V6(ip) => {
                    bytes.push(4);
                    bytes.extend(ip.octets());
                }
            },
            Self::Domain { host, .. } => {
                ensure_domain(host)?;
                bytes.extend([3, host.len() as u8]);
                bytes.extend(host.as_bytes());
            }
        }
        bytes.extend(self.port().to_be_bytes());
        Ok(())
    }
}

fn ensure_domain(host: &str) -> Result<()> {
    ensure!(
        !host.is_empty() && host.len() <= 255,
        "SOCKS5 domain must be 1-255 bytes"
    );
    ensure!(
        host.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')),
        "invalid SOCKS5 domain"
    );
    // A trailing dot names the same host yet misses host rules; HTTP authorities reject it too.
    ensure!(
        !host.starts_with('.') && !host.ends_with('.') && !host.contains(".."),
        "invalid SOCKS5 domain"
    );
    Ok(())
}

/// Decodes one address while leaving UDP payload bytes untouched.
pub fn decode_address(bytes: &[u8]) -> Result<(Address, usize)> {
    let tag = *bytes
        .first()
        .ok_or_else(|| anyhow::anyhow!("truncated SOCKS5 address"))?;
    let (start, length) = match tag {
        1 => (1, 4),
        4 => (1, 16),
        3 => (
            2,
            usize::from(
                *bytes
                    .get(1)
                    .ok_or_else(|| anyhow::anyhow!("truncated SOCKS5 domain"))?,
            ),
        ),
        _ => anyhow::bail!("unsupported SOCKS5 address type"),
    };
    let end = start + length;
    ensure!(bytes.len() >= end + 2, "truncated SOCKS5 address");
    let port = u16::from_be_bytes([bytes[end], bytes[end + 1]]);
    let address = match tag {
        1 => Address::Ip(SocketAddr::new(
            Ipv4Addr::from(<[u8; 4]>::try_from(&bytes[start..end])?).into(),
            port,
        )),
        4 => Address::Ip(SocketAddr::new(
            Ipv6Addr::from(<[u8; 16]>::try_from(&bytes[start..end])?).into(),
            port,
        )),
        _ => {
            let host = std::str::from_utf8(&bytes[start..end])?;
            ensure_domain(host)?;
            Address::Domain {
                host: host.into(),
                port,
            }
        }
    };
    Ok((address, end + 2))
}

pub async fn read_address(reader: &mut (impl AsyncRead + Unpin + ?Sized)) -> Result<Address> {
    let tag = reader.read_u8().await?;
    let mut bytes = vec![tag];
    let length = match tag {
        1 => 4,
        4 => 16,
        3 => {
            let length = reader.read_u8().await?;
            ensure!(length != 0, "empty SOCKS5 domain");
            bytes.push(length);
            usize::from(length)
        }
        _ => anyhow::bail!("unsupported SOCKS5 address type"),
    };
    let start = bytes.len();
    bytes.resize(start + length + 2, 0);
    reader.read_exact(&mut bytes[start..]).await?;
    Ok(decode_address(&bytes)?.0)
}
