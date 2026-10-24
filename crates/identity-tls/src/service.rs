use crate::{Target, identity::Identity};
use firemage_identity_worker::Channel;
use std::{
    collections::HashMap,
    os::{
        fd::FromRawFd,
        unix::net::{UnixDatagram, UnixStream},
    },
    sync::Arc,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub fn run_inherited() -> anyhow::Result<()> {
    let control = unsafe { UnixDatagram::from_raw_fd(3) };
    control.set_read_timeout(Some(Duration::from_secs(10)))?;
    let (message, fd) = firemage_worker_sandbox::channel::receive(&control, 32)?;
    anyhow::ensure!(
        message == b"initialize-v1",
        "invalid TLS worker initialization"
    );
    let initial =
        UnixStream::from(fd.ok_or_else(|| anyhow::anyhow!("missing TLS loading channel"))?);
    initial.set_nonblocking(true)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let channel = Channel::new(control)?;
        let mut initial = tokio::net::UnixStream::from_std(initial)?;
        firemage_worker_sandbox::confine(32, 384)?;
        let (identity, targets) = tokio::time::timeout(Duration::from_secs(10), async {
            let size = initial.read_u32().await? as usize;
            anyhow::ensure!(size <= 3 * 1024 * 1024, "TLS initialization exceeds 3 MiB");
            let mut bytes = zeroize::Zeroizing::new(vec![0; size]);
            initial.read_exact(&mut bytes).await?;
            let initial: crate::configuration::Initialization = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("invalid TLS initialization"))?;
            let identity = Arc::new(Identity::parse(&initial.key, &initial.system_roots_pem)?);
            let targets = initial
                .key
                .targets
                .iter()
                .map(|target| (target.id.clone(), target.clone()))
                .collect();
            anyhow::Ok((identity, targets))
        })
        .await??;
        drop(initial);
        channel.send(b"ready-v1", None).await?;
        serve(channel, identity, targets).await
    })
}
async fn serve(
    channel: Channel,
    identity: Arc<Identity>,
    targets: HashMap<String, Target>,
) -> anyhow::Result<()> {
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            result=channel.receive_fds()=>{
                let (id,mut descriptors)=result?;
                anyhow::ensure!(descriptors.len()==2,"TLS connection requires two descriptors");
                let plain=descriptors.pop().unwrap();let encrypted=descriptors.pop().unwrap();
                let id=std::str::from_utf8(&id).map_err(|_|anyhow::anyhow!("invalid TLS target"))?;
                let Some(target)=targets.get(id).cloned() else {continue;};
                let encrypted=UnixStream::from(encrypted);
                let plain=UnixStream::from(plain);
                if connections.len()>=32 {continue;}
                encrypted.set_nonblocking(true)?;plain.set_nonblocking(true)?;
                let identity=identity.clone();
                connections.spawn(async move {connection(identity,target,tokio::net::UnixStream::from_std(encrypted)?,tokio::net::UnixStream::from_std(plain)?).await});
            }
            _=connections.join_next(), if !connections.is_empty()=>{}
        }
    }
}
async fn connection(
    identity: Arc<Identity>,
    target: Target,
    encrypted: tokio::net::UnixStream,
    mut plain: tokio::net::UnixStream,
) -> anyhow::Result<()> {
    let (config, proof) = identity.configuration(&target)?;
    let url = url::Url::parse(&target.origin)?;
    let name = tokio_rustls::rustls::pki_types::ServerName::try_from(
        url.host_str()
            .ok_or_else(|| anyhow::anyhow!("missing TLS hostname"))?
            .trim_matches(['[', ']'])
            .to_owned(),
    )?;
    let mut tls = match tokio::time::timeout(
        Duration::from_secs(10),
        tokio_rustls::TlsConnector::from(config).connect(name, encrypted),
    )
    .await
    {
        Err(_) => {
            plain.write_u8(2).await?;
            anyhow::bail!("TLS handshake exceeded its deadline");
        }
        Ok(Err(_)) => {
            plain.write_u8(3).await?;
            anyhow::bail!("TLS server verification or handshake failed");
        }
        Ok(Ok(tls)) => tls,
    };
    if !proof.is_authenticated() {
        plain.write_u8(4).await?;
        anyhow::bail!("TLS client certificate was not presented");
    }
    plain.write_u8(1).await?;
    tokio::io::copy_bidirectional(&mut plain, &mut tls).await?;
    Ok(())
}
