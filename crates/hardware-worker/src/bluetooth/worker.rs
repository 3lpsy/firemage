#![allow(unsafe_code)]
use super::proxy::{Pending, Proxy};
use crate::{
    channel::Channel,
    message::{Parent, Worker},
};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

struct Bus(std::process::Child);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub(crate) async fn run(channel: Arc<Channel>, uid: u32) -> Result<()> {
    ensure!(
        uid > 0 && unsafe { libc::geteuid() } == uid,
        "invalid Bluetooth frontend identity"
    );
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("/dbus-daemon");
    command
        .args(["--nofork", "--nopidfile", "--config-file=/bus.conf"])
        .env_clear()
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    unsafe {
        command.pre_exec(|| {
            for (resource, value) in [
                (libc::RLIMIT_AS, 256 * 1024 * 1024u64),
                (libc::RLIMIT_NOFILE, 256),
                (libc::RLIMIT_NPROC, 2),
                (libc::RLIMIT_CORE, 0),
            ] {
                let limit = libc::rlimit {
                    rlim_cur: value,
                    rlim_max: value,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut bus = Bus(command.spawn()?);
    let socket = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match tokio::net::UnixStream::connect("/bus/socket").await {
                Ok(socket) => break Ok(socket),
                Err(_) => {
                    ensure!(bus.0.try_wait()?.is_none(), "private Bluetooth bus failed");
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        }
    })
    .await??;
    firemage_worker_sandbox::confine_private_bus(64, 512)?;
    let cancel = CancellationToken::new();
    let pending = Arc::new(Pending::default());
    let broker = Arc::new(Proxy {
        channel: channel.clone(),
        pending: pending.clone(),
    });
    let (events, event_receiver) = mpsc::channel(128);
    let (ready, mut ready_receiver) = oneshot::channel();
    let mut frontend = tokio::spawn(firemage_hardware_bluetooth::serve_frontend(
        socket,
        uid,
        broker.clone(),
        event_receiver,
        ready,
        cancel.clone(),
    ));
    let mut name = None;
    let mut connections = BTreeMap::<u64, CancellationToken>::new();
    let mut tasks = tokio::task::JoinSet::new();
    let result=async{
        loop{tokio::select!{
            result=&mut frontend=>{result??;break;},
            ready=&mut ready_receiver,if name.is_none()=>{name=Some(ready?);channel.send(&Worker::Ready,None).await?;},
            Some(result)=tasks.join_next(),if !tasks.is_empty()=>{let (connection,up,down)=result?;connections.remove(&connection);channel.send(&Worker::Closed{connection,bytes_up:up,bytes_down:down},None).await?;},
            message=channel.receive::<Parent>()=>{
                let (message,fd)=message?;
                match (message,fd){
                    (Parent::Open{connection,domain},Some(fd))=>{
                        let frontend=name.clone().ok_or_else(||anyhow::anyhow!("Bluetooth frontend is not ready"))?;
                        ensure!(connection>0&&connections.len()<64&&!connections.contains_key(&connection),"invalid Bluetooth connection");
                        let guest=crate::transport::stream(fd,domain)?;
                        let private=tokio::net::UnixStream::connect("/bus/socket").await?;
                        let token=cancel.child_token();connections.insert(connection,token.clone());let observer=broker.clone();
                        tasks.spawn(async move{let (up,down)=firemage_hardware_bluetooth::serve_edge_observed(guest,private,&frontend,token,Some(observer)).await.unwrap_or_default();(connection,up,down)});
                    }
                    (Parent::Close{connection},None)=>{if let Some(token)=connections.get(&connection){token.cancel();}},
                    (Parent::BluetoothReply{request,length},Some(fd))=>pending.reply(request,Ok(crate::payload::read_bytes(fd,length)?))?,
                    (Parent::BluetoothDenied{request,reason},None)=>pending.reply(request,Err(reason))?,
                    (Parent::BluetoothEvent{length},Some(fd))=>{events.try_send(serde_json::from_slice(&crate::payload::read_bytes(fd,length)?)?).map_err(|_|anyhow::anyhow!("Bluetooth event capacity exceeded"))?;},
                    (Parent::Shutdown,None)=>break,
                    _=>anyhow::bail!("invalid Bluetooth control message"),
                }
            }
        }}
        anyhow::Ok(())
    }.await;
    cancel.cancel();
    while tasks.join_next().await.is_some() {}
    frontend.abort();
    let _ = frontend.await;
    result
}
