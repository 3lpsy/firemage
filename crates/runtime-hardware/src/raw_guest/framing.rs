use anyhow::{Result, ensure};
use firemage_guest_control_protocol::{
    MAX_FRAME_BYTES, UsbDataHello, UsbDataReady, decode, encode,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

pub(super) async fn handshake(stream: &mut UnixStream, hello: &UsbDataHello) -> Result<()> {
    hello.ensure_valid()?;
    let request = encode(hello)?;
    stream.write_u32(request.len() as u32).await?;
    stream.write_all(&request).await?;
    let length = stream.read_u32().await? as usize;
    ensure!(
        length > 0 && length <= MAX_FRAME_BYTES,
        "invalid USB handshake length"
    );
    // Read exactly the acknowledgement; the following byte may already be a kernel USB/IP frame.
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    let ready: UsbDataReady = decode(&bytes)?;
    ready.ensure_valid()?;
    Ok(())
}
