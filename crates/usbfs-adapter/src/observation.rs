use anyhow::{Result, ensure};
use firemage_usbip_protocol::LayoutObservation;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Initial {
    pub devid: u32,
    pub descriptors: Vec<u8>,
    pub observed: LayoutObservation,
}

/// Fixed read-only channel to the owner of this exact device lease; requests carry no selector.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UsbfsLayout {
    pub observed: LayoutObservation,
    pub intervals: Vec<(u8, u8)>,
    pub speed: u8,
}

pub struct Observer {
    connection: UnixStream,
}
impl Observer {
    pub fn new(connection: UnixStream) -> Result<Self> {
        connection.set_read_timeout(Some(Duration::from_secs(3)))?;
        connection.set_write_timeout(Some(Duration::from_secs(3)))?;
        Ok(Self { connection })
    }
    pub fn initial(&mut self) -> Result<Initial> {
        self.request(b"{\"op\":\"initial\"}\n", 400_000)
    }
    pub(crate) fn cached(&mut self) -> Result<UsbfsLayout> {
        self.request(b"{\"op\":\"usbfs_layout\"}\n", 16_384)
    }
    fn request<T: DeserializeOwned>(&mut self, request: &[u8], maximum: usize) -> Result<T> {
        let deadline = Instant::now() + Duration::from_secs(3);
        self.connection.write_all(request)?;
        let mut bytes = Vec::new();
        loop {
            ensure!(bytes.len() < maximum, "USBFS observation exceeds bound");
            let remaining = deadline.saturating_duration_since(Instant::now());
            ensure!(!remaining.is_zero(), "USBFS observation timed out");
            self.connection.set_read_timeout(Some(remaining))?;
            let mut byte = [0];
            self.connection.read_exact(&mut byte)?;
            if byte[0] == b'\n' {
                return Ok(serde_json::from_slice(&bytes)?);
            }
            bytes.push(byte[0]);
        }
    }
}
