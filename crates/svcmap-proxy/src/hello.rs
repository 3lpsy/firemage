use crate::BoxStream;
use std::io::{self, Cursor};
use tokio::io::AsyncReadExt;
use tokio_rustls::rustls;

/// Parse bounded TLS records through rustls and retain every byte for passthrough.
pub(crate) async fn server_name(stream: &mut BoxStream) -> io::Result<(String, Vec<u8>)> {
    let mut acceptor = rustls::server::Acceptor::default();
    let mut prefix = Vec::new();
    loop {
        let mut header = [0u8; 5];
        stream.read_exact(&mut header).await?;
        let size = u16::from_be_bytes([header[3], header[4]]) as usize;
        if header[0] != 22 || size == 0 || size > 18432 || prefix.len() + size + 5 > 65536 {
            return Err(io::Error::other("invalid service ClientHello"));
        }
        let start = prefix.len();
        prefix.extend_from_slice(&header);
        prefix.resize(start + 5 + size, 0);
        stream.read_exact(&mut prefix[start + 5..]).await?;
        acceptor.read_tls(&mut Cursor::new(&prefix[start..]))?;
        match acceptor.accept() {
            Ok(Some(accepted)) => {
                let hello = accepted.client_hello();
                let name = hello
                    .server_name()
                    .ok_or_else(|| io::Error::other("service requires visible SNI"))?;
                return Ok((
                    firemage_svcmap::normalize_hostname(name).map_err(io::Error::other)?,
                    prefix,
                ));
            }
            Ok(None) => {}
            Err(_) => return Err(io::Error::other("invalid service ClientHello")),
        }
    }
}
