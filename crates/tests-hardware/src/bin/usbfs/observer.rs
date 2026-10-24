use anyhow::{Result, ensure};
use firemage_hardware_worker::UsbfsObserver;
use firemage_usbfs_adapter::{Initial, UsbfsLayout};
use serde::de::DeserializeOwned;
use std::{future::Future, pin::Pin, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::Mutex,
};

pub(super) struct Observer(Mutex<UnixStream>);

impl Observer {
    pub fn new(connection: UnixStream) -> Self {
        Self(Mutex::new(connection))
    }

    pub async fn initial(&self) -> Result<Initial> {
        self.request(b"{\"op\":\"initial\"}\n", 400_000).await
    }

    async fn request<T: DeserializeOwned>(&self, operation: &[u8], maximum: usize) -> Result<T> {
        tokio::time::timeout(Duration::from_secs(3), async {
            let mut connection = self.0.lock().await;
            connection.write_all(operation).await?;
            let mut bytes = Vec::new();
            loop {
                ensure!(
                    bytes.len() < maximum,
                    "USBFS proof observation exceeds bound"
                );
                let byte = connection.read_u8().await?;
                if byte == b'\n' {
                    return Ok(serde_json::from_slice(&bytes)?);
                }
                bytes.push(byte);
            }
        })
        .await?
    }
}

impl UsbfsObserver for Observer {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<UsbfsLayout>> + Send + '_>> {
        Box::pin(self.request(b"{\"op\":\"usbfs_layout\"}\n", 16_384))
    }
}
