use crate::{Address, read_address};
use anyhow::{Result, ensure};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Connect,
    Bind,
    UdpAssociate,
    Unsupported(u8),
}

impl Command {
    pub fn byte(self) -> u8 {
        match self {
            Self::Connect => 1,
            Self::Bind => 2,
            Self::UdpAssociate => 3,
            Self::Unsupported(value) => value,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub command: Command,
    pub address: Address,
}

impl Request {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = vec![5, self.command.byte(), 0];
        self.address.encode(&mut bytes)?;
        Ok(bytes)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub code: u8,
    pub bound: Address,
}

/// Methods are bounded by their one-byte count. The listener decides which it permits.
pub async fn read_greeting(reader: &mut (impl AsyncRead + Unpin + ?Sized)) -> Result<Vec<u8>> {
    ensure!(reader.read_u8().await? == 5, "invalid SOCKS version");
    let count = usize::from(reader.read_u8().await?);
    ensure!(count > 0, "SOCKS5 greeting has no authentication methods");
    let mut methods = vec![0; count];
    reader.read_exact(&mut methods).await?;
    Ok(methods)
}

pub async fn read_request(reader: &mut (impl AsyncRead + Unpin + ?Sized)) -> Result<Request> {
    let mut header = [0; 3];
    reader.read_exact(&mut header).await?;
    ensure!(
        header[0] == 5 && header[2] == 0,
        "invalid SOCKS5 request header"
    );
    let command = match header[1] {
        1 => Command::Connect,
        2 => Command::Bind,
        3 => Command::UdpAssociate,
        value => Command::Unsupported(value),
    };
    let address = read_address(reader).await?;
    if command == Command::Connect {
        ensure!(
            address.port() != 0,
            "SOCKS5 CONNECT requires a destination port"
        );
    }
    Ok(Request { command, address })
}

pub async fn read_reply(reader: &mut (impl AsyncRead + Unpin + ?Sized)) -> Result<Reply> {
    let mut header = [0; 3];
    reader.read_exact(&mut header).await?;
    ensure!(
        header[0] == 5 && header[1] <= 8 && header[2] == 0,
        "invalid SOCKS5 reply header"
    );
    Ok(Reply {
        code: header[1],
        bound: read_address(reader).await?,
    })
}

pub async fn write_reply(
    writer: &mut (impl AsyncWrite + Unpin + ?Sized),
    reply: &Reply,
) -> Result<()> {
    ensure!(reply.code <= 8, "invalid SOCKS5 reply code");
    let mut bytes = vec![5, reply.code, 0];
    reply.bound.encode(&mut bytes)?;
    writer.write_all(&bytes).await?;
    Ok(())
}
