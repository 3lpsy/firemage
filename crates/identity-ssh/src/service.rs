#![allow(unsafe_code)]
use crate::{KeyLoad, Policy};
use firemage_identity_worker::Channel;
use std::{
    collections::HashMap,
    os::{
        fd::FromRawFd,
        unix::net::{UnixDatagram, UnixStream},
    },
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::io::AsyncReadExt;
use zeroize::Zeroizing;

pub fn run_inherited() -> anyhow::Result<()> {
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    anyhow::ensure!(
        unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) } == 0,
        "cannot disable SSH worker core dumps"
    );
    let control = unsafe { UnixDatagram::from_raw_fd(3) };
    control.set_read_timeout(Some(Duration::from_secs(10)))?;
    let (message, fd) = firemage_worker_sandbox::channel::receive(&control, 32)?;
    anyhow::ensure!(
        message == b"initialize-v1",
        "invalid SSH worker initialization"
    );
    let initial =
        UnixStream::from(fd.ok_or_else(|| anyhow::anyhow!("missing SSH loading channel"))?);
    initial.set_nonblocking(true)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut command = Command::new("/ssh-agent");
    command
        .args(["-D", "-a", "/agent/socket", "-P", ""])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    unsafe {
        command.pre_exec(|| {
            for (resource, value) in [
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_AS, 384 * 1024 * 1024),
                (libc::RLIMIT_NOFILE, 128),
                (libc::RLIMIT_NPROC, 1),
            ] {
                let limit = libc::rlimit {
                    rlim_cur: value,
                    rlim_max: value,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    let _backend = firemage_worker_sandbox::WorkerProcess { child, relay: None };
    runtime.block_on(async move {
        let control = Arc::new(Channel::new(control)?);
        let mut initial = tokio::net::UnixStream::from_std(initial)?;
        firemage_worker_sandbox::confine_private_bus(32, 384)?;
        let loaded = tokio::time::timeout(Duration::from_secs(10), async {
            let length = initial.read_u32().await? as usize;
            anyhow::ensure!(
                length > 0 && length <= 3 * 1024 * 1024,
                "SSH worker initialization exceeds its limit"
            );
            let mut bytes = Zeroizing::new(vec![0; length]);
            initial.read_exact(&mut bytes).await?;
            let keys: Vec<KeyLoad> = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("invalid SSH worker initialization"))?;
            anyhow::ensure!(
                !keys.is_empty() && keys.len() <= 32,
                "invalid SSH worker key count"
            );
            let mut agent = loop {
                match tokio::net::UnixStream::connect("/agent/socket").await {
                    Ok(stream) => break stream,
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            };
            let mut policies = HashMap::<String, Policy>::new();
            let mode = (keys[0]
                .policies
                .first()
                .map(|p| (p.purpose, p.require_host_bound)))
            .ok_or_else(|| anyhow::anyhow!("SSH key has no bindings"))?;
            for key in &keys {
                for policy in &key.policies {
                    anyhow::ensure!(
                        (policy.purpose, policy.require_host_bound) == mode,
                        "SSH worker cannot mix credential purposes or host-bound modes"
                    );
                    anyhow::ensure!(
                        policies
                            .insert(policy.binding_id.clone(), policy.clone())
                            .is_none(),
                        "duplicate SSH worker binding"
                    );
                }
                crate::backend::load(&mut agent, key).await?;
            }
            anyhow::Ok(policies)
        })
        .await
        .map_err(|_| anyhow::anyhow!("SSH worker loading exceeded 10 seconds"))??;
        drop(initial);
        control.send(b"ready-v1", None).await?;
        serve(control, loaded).await
    })
}
async fn serve(channel: Arc<Channel>, policies: HashMap<String, Policy>) -> anyhow::Result<()> {
    let mut tasks = tokio::task::JoinSet::new();
    let rate = Arc::new(tokio::sync::Mutex::new(tokio::time::Instant::now()));
    let (events, mut observations) =
        tokio::sync::mpsc::channel::<firemage_identity_worker::Event>(32);
    loop {
        tokio::select! {
            message=channel.receive()=>{
                let (message,fd)=message?;
                if message==b"stop-v1" {break;}
                if tasks.len()>=32 {drop(fd);continue;}
                let binding=std::str::from_utf8(&message).map_err(|_|anyhow::anyhow!("invalid SSH broker control message"))?;
                let policy=policies.get(binding).ok_or_else(||anyhow::anyhow!("SSH binding is not loaded"))?.clone();
                let client=UnixStream::from(fd.ok_or_else(||anyhow::anyhow!("missing SSH broker connection"))?);
                client.set_nonblocking(true)?;
                let client=tokio::net::UnixStream::from_std(client)?;
                let backend=tokio::net::UnixStream::connect("/agent/socket").await?;
                let rate=rate.clone();let events=events.clone();
                tasks.spawn(async move {crate::backend::serve(client,backend,policy,rate,events).await});
            }
            event=observations.recv()=>{if let Some(event)=event {let bytes=serde_json::to_vec(&event)?;let _=tokio::time::timeout(Duration::from_millis(50),channel.send(&bytes,None)).await;}},
            _=tasks.join_next(), if !tasks.is_empty()=>{}
        }
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    Ok(())
}
