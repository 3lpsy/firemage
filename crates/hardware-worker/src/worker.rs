#![allow(unsafe_code)]
use crate::{
    channel::Channel,
    message::{Parent, Worker},
    proxy::{Pending, Proxy},
};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    os::{fd::FromRawFd, unix::net::UnixDatagram},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

pub fn run_inherited() -> Result<()> {
    let socket = unsafe { UnixDatagram::from_raw_fd(3) };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let channel = Arc::new(Channel::new(socket)?);
        let (message, fd) = tokio::time::timeout(std::time::Duration::from_secs(5), channel.receive::<Parent>()).await??;
        if let Parent::RawInitialize { generation, devid, length, observed } = message {
            return crate::usbip::run(channel, generation, devid, length, observed, fd).await;
        }
        ensure!(fd.is_none(),"invalid hardware initialization descriptor");
        let Parent::Initialize {generation,bluetooth_uid}=message else {anyhow::bail!("invalid hardware initialization");};
        ensure!(generation>0,"invalid hardware generation");
        if let Some(uid)=bluetooth_uid {return crate::bluetooth::worker::run(channel,uid).await;}
        firemage_worker_sandbox::confine(64, 256)?;
        channel.send(&Worker::Ready, None).await?;
        let pending = Arc::new(Pending::default());
        let mut connections = BTreeMap::<u64, CancellationToken>::new();
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                    let (connection, up, down) = result?;
                    connections.remove(&connection);
                    pending.close(connection);
                    channel.send(&Worker::Closed { connection, bytes_up: up, bytes_down: down }, None).await?;
                }
                message = channel.receive::<Parent>() => {
                    let (message, fd) = message?;
                    match (message, fd) {
                        (Parent::Open { connection, domain }, Some(fd)) => {
                            ensure!(connection > 0 && connections.len() < 64 && !connections.contains_key(&connection), "invalid hardware connection");
                            let stream = crate::transport::stream(fd,domain)?;
                            let cancel = CancellationToken::new();
                            connections.insert(connection, cancel.clone());
                            let broker = Arc::new(Proxy { connection, channel: channel.clone(), pending: pending.clone() });
                            tasks.spawn(async move {
                                let (up, down) = firemage_hardware_usbmuxd::serve(stream, broker, cancel).await.unwrap_or_default();
                                (connection, up, down)
                            });
                        }
                        (Parent::Close { connection }, None) => { if let Some(cancel) = connections.get(&connection) { cancel.cancel(); } }
                        (Parent::Reply { request, kind }, fd) => pending.reply(request, kind, fd)?,
                        (Parent::Event { connection, length }, Some(fd)) => pending.event(connection, length, fd)?,
                        (Parent::Shutdown, None) => break,
                        _ => anyhow::bail!("invalid hardware control message"),
                    }
                }
            }
        }
        for cancel in connections.values() { cancel.cancel(); }
        while tasks.join_next().await.is_some() {}
        Ok(())
    })
}
