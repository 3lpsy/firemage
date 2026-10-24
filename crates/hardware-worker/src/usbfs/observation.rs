use std::{sync::Arc, time::Duration};

use anyhow::{Result, ensure};
use firemage_usbfs_adapter::Initial;
use serde::Deserialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

use super::model::UsbfsObserver;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Initial,
    UsbfsLayout,
}

pub(super) async fn serve(
    mut connection: UnixStream,
    initial: Initial,
    observer: Arc<dyn UsbfsObserver>,
) -> Result<()> {
    ensure!(
        matches!(read(&mut connection).await?, Request::Initial),
        "USBFS observer expected initialization"
    );
    send(&mut connection, &initial, 400_000).await?;
    loop {
        ensure!(
            matches!(read(&mut connection).await?, Request::UsbfsLayout),
            "USBFS observer accepts only fixed layout reads"
        );
        let observed = tokio::time::timeout(Duration::from_secs(3), observer.observe()).await??;
        send(&mut connection, &observed, 16_384).await?;
    }
}

async fn read(connection: &mut UnixStream) -> Result<Request> {
    // No buffered unbounded line read: a compromised adapter gets one small fixed operation at a time.
    let first = connection.read_u8().await?;
    tokio::time::timeout(Duration::from_secs(3), async {
        let mut bytes = vec![first];
        loop {
            ensure!(bytes.len() < 64, "USBFS observer request exceeds bound");
            let byte = connection.read_u8().await?;
            if byte == b'\n' {
                return Ok(serde_json::from_slice(&bytes)?);
            }
            bytes.push(byte);
        }
    })
    .await?
}

async fn send(
    connection: &mut UnixStream,
    value: &impl serde::Serialize,
    maximum: usize,
) -> Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() <= maximum,
        "USBFS observer response exceeds bound"
    );
    bytes.push(b'\n');
    tokio::time::timeout(Duration::from_secs(3), connection.write_all(&bytes)).await??;
    Ok(())
}
