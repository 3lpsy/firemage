use anyhow::{Result, ensure};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

pub async fn denied() -> Result<()> {
    let address = std::env::var("DBUS_SYSTEM_BUS_ADDRESS")?;
    let fields: std::collections::HashMap<_, _> = address
        .strip_prefix("tcp:")
        .ok_or_else(|| anyhow::anyhow!("FD negotiation probe requires the guest TCP bus"))?
        .split(',')
        .filter_map(|field| field.split_once('='))
        .collect();
    let host = fields
        .get("host")
        .ok_or_else(|| anyhow::anyhow!("missing bus host"))?;
    let port = fields
        .get("port")
        .ok_or_else(|| anyhow::anyhow!("missing bus port"))?
        .parse::<u16>()?;
    let mut stream = BufReader::new(TcpStream::connect((*host, port)).await?);
    stream.write_all(b"\0AUTH ANONYMOUS\r\n").await?;
    let mut response = String::new();
    stream.read_line(&mut response).await?;
    ensure!(
        response.starts_with("OK "),
        "anonymous baseline authentication failed"
    );
    stream.write_all(b"NEGOTIATE_UNIX_FD\r\n").await?;
    response.clear();
    stream.read_line(&mut response).await?;
    ensure!(
        response.starts_with("ERROR "),
        "guest negotiated file-descriptor support: {response}"
    );
    Ok(())
}
