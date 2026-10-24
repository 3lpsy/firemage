use crate::{DatagramDirection, ServiceObservation, WorkerConfig};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io,
    os::{
        fd::{OwnedFd, RawFd},
        unix::net::UnixDatagram,
    },
};
use tokio::io::unix::AsyncFd;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) enum ParentMessage {
    Initialize(Box<WorkerConfig>),
    Connected {
        request_id: u64,
    },
    Rejected {
        request_id: u64,
    },
    Datagram {
        packet_id: u64,
        association: u64,
        direction: DatagramDirection,
        #[serde(with = "encoded_bytes")]
        bytes: Vec<u8>,
    },
    Shutdown,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) enum WorkerMessage {
    Ready {
        certificate_expiry: Option<i64>,
    },
    Connect {
        request_id: u64,
        route_id: String,
        generation: u64,
    },
    Release {
        connection_id: u64,
    },
    Observe(ServiceObservation),
    Datagram {
        packet_id: u64,
        association: u64,
        direction: DatagramDirection,
        #[serde(with = "encoded_bytes")]
        bytes: Vec<u8>,
    },
}
pub(crate) const MAX: usize = 192 * 1024;
pub(crate) struct Channel(pub AsyncFd<UnixDatagram>);
impl Channel {
    pub fn new(socket: UnixDatagram) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self(AsyncFd::new(socket)?))
    }
    pub async fn send<T: Serialize>(&self, message: &T, fd: Option<RawFd>) -> io::Result<()> {
        let data = serde_json::to_vec(message).map_err(io::Error::other)?;
        if data.len() > MAX {
            return Err(io::Error::other("service control message too large"));
        }
        loop {
            let mut ready = self.0.writable().await?;
            match ready.try_io(|inner| send(inner.get_ref(), &data, fd)) {
                Ok(result) => return result,
                Err(_) => continue,
            }
        }
    }
    pub async fn receive_budgeted<T: DeserializeOwned>(
        &self,
        budget: &mut crate::budget::ReceiveBudget,
    ) -> io::Result<(T, Option<OwnedFd>)> {
        loop {
            let mut ready = self.0.readable().await?;
            match ready.try_io(|inner| receive_frame(inner.get_ref())) {
                Ok(result) => {
                    let (data, fd) = result?;
                    budget.charge(data.len())?;
                    return Ok((serde_json::from_slice(&data).map_err(io::Error::other)?, fd));
                }
                Err(_) => continue,
            }
        }
    }
    pub async fn receive<T: DeserializeOwned>(&self) -> io::Result<(T, Option<OwnedFd>)> {
        loop {
            let mut ready = self.0.readable().await?;
            match ready.try_io(|inner| receive(inner.get_ref())) {
                Ok(result) => return result,
                Err(_) => continue,
            }
        }
    }
}
pub(crate) fn send(socket: &UnixDatagram, data: &[u8], fd: Option<RawFd>) -> io::Result<()> {
    firemage_worker_sandbox::channel::send(socket, data, fd)
}
pub(crate) fn receive<T: DeserializeOwned>(
    socket: &UnixDatagram,
) -> io::Result<(T, Option<OwnedFd>)> {
    let (data, fd) = receive_frame(socket)?;
    let value = serde_json::from_slice(&data).map_err(io::Error::other)?;
    Ok((value, fd))
}
fn receive_frame(socket: &UnixDatagram) -> io::Result<(Vec<u8>, Option<OwnedFd>)> {
    firemage_worker_sandbox::channel::receive(socket, MAX)
}

mod encoded_bytes {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let value = String::deserialize(deserializer)?;
        if value.len() > 87344 {
            return Err(D::Error::custom("service datagram exceeds bound"));
        }
        STANDARD.decode(value).map_err(D::Error::custom)
    }
}
