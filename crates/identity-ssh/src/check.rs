#![allow(unsafe_code)]
use crate::{Policy, SshWorker};
use std::{
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncWrite};

static CHECKS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub async fn check_git(
    worker: &SshWorker,
    binding: &str,
    public: &ssh_key::PublicKey,
) -> anyhow::Result<()> {
    use signature::Verifier;
    use ssh_encoding::Decode;
    let mut data = b"SSHSIG".to_vec();
    crate::write_string(&mut data, b"git");
    crate::write_string(&mut data, b"");
    crate::write_string(&mut data, b"sha512");
    let mut challenge = [0u8; 64];
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut challenge)?;
    crate::write_string(&mut data, &challenge);
    let mut request = vec![13];
    crate::write_string(&mut request, &public.to_bytes()?);
    crate::write_string(&mut request, &data);
    let flags: u32 = if public.algorithm().is_rsa() { 4 } else { 0 };
    request.extend(flags.to_be_bytes());
    let mut stream = worker.connect(binding).await?;
    let response = tokio::time::timeout(
        Duration::from_secs(10),
        crate::backend::exchange(&mut stream, &request),
    )
    .await??;
    let mut reader = crate::Reader::new(&response)?;
    anyhow::ensure!(
        reader.byte()? == 14,
        "Git signing was refused by the credential worker"
    );
    let mut bytes = reader.string()?;
    let signature = ssh_key::Signature::decode(&mut bytes)?;
    anyhow::ensure!(bytes.is_empty(), "invalid Git signature response");
    reader.ensure_end()?;
    public
        .key_data()
        .verify(&data, &signature)
        .map_err(|_| anyhow::anyhow!("Git signature verification failed"))
}

pub async fn check_ssh<S>(worker: &SshWorker, policy: &Policy, mut stream: S) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let _permit = CHECKS
        .try_acquire()
        .map_err(|_| anyhow::anyhow!("two connection checks are already running; retry shortly"))?;
    policy.validate()?;
    let directory = tempfile::tempdir()?;
    let file = |name: &str| directory.path().join(name);
    let public = if policy.certificate.is_some() {
        ssh_key::Certificate::from_bytes(&policy.key)?.to_openssh()?
    } else {
        ssh_key::PublicKey::from_bytes(&policy.key)?.to_openssh()?
    };
    std::fs::write(file("identity.pub"), public)?;
    let mut known_hosts = String::new();
    for host in &policy.hosts {
        known_hosts.push_str(&format!(
            "{}{} {}\n",
            if host.is_ca { "@cert-authority " } else { "" },
            policy.host,
            ssh_key::PublicKey::from_bytes(&host.key)?.to_openssh()?
        ));
    }
    std::fs::write(file("known_hosts"), known_hosts)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let transport = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await?;
        tokio::io::copy_bidirectional(&mut client, &mut stream).await?;
        anyhow::Ok(())
    });
    let socket = tokio::net::UnixListener::bind(file("agent.sock"))?;
    let worker = worker.clone();
    let binding = policy.binding_id.clone();
    let agent = tokio::spawn(async move {
        let (mut client, _) = socket.accept().await?;
        let mut upstream = worker.connect(&binding).await?;
        tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
        anyhow::Ok(())
    });
    let _relays = Relays([transport.abort_handle(), agent.abort_handle()]);
    let executable = std::fs::File::open("/usr/bin/ssh")?;
    let metadata = executable.metadata()?;
    anyhow::ensure!(
        metadata.uid() == 0 && metadata.mode() & 0o022 == 0 && metadata.is_file(),
        "SSH checker requires a root-owned OpenSSH client"
    );
    let descriptor = executable.as_raw_fd();
    let mut command = tokio::process::Command::new(format!("/proc/self/fd/{descriptor}"));
    command
        .env_clear()
        .env("LC_ALL", "C")
        .arg("-M")
        .arg("-S")
        .arg(file("control.sock"))
        .args([
            "-F",
            "/dev/null",
            "-N",
            "-p",
            &port.to_string(),
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectionAttempts=1",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "PreferredAuthentications=publickey",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "GlobalKnownHostsFile=/dev/null",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "ForwardAgent=no",
            "-o",
            "PermitLocalCommand=no",
        ])
        .arg("-o")
        .arg(format!("IdentityAgent={}", file("agent.sock").display()))
        .arg("-o")
        .arg(format!(
            "UserKnownHostsFile={}",
            file("known_hosts").display()
        ))
        .arg("-o")
        .arg(format!("HostKeyAlias={}", policy.host))
        .arg("-o")
        .arg(format!(
            "PubkeyAuthentication={}",
            if policy.require_host_bound {
                "host-bound"
            } else {
                "unbound"
            }
        ))
        .arg("-i")
        .arg(file("identity.pub"))
        .arg("-l")
        .arg(&policy.users[0])
        .arg("127.0.0.1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(descriptor, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = Child(Some(command.spawn()?));
    let result = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if child.0.as_mut().ok_or_else(|| anyhow::anyhow!("SSH authentication process already stopped"))?.try_wait()?.is_some() { anyhow::bail!("SSH authentication failed; check the granted username, server authorization, certificate and host-bound support"); }
            if file("control.sock").exists() {
                let mut verify = tokio::process::Command::new(format!("/proc/self/fd/{descriptor}"));
                verify.env_clear().args(["-F","/dev/null","-S"]).arg(file("control.sock")).args(["-O","check","ignored"])
                    .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
                unsafe { verify.pre_exec(move || { if libc::fcntl(descriptor, libc::F_SETFD, 0) < 0 { return Err(std::io::Error::last_os_error()); } Ok(()) }); }
                let mut probe = Child(Some(verify.spawn()?));
                let status = probe.0.as_mut().ok_or_else(|| anyhow::anyhow!("SSH control check already stopped"))?.wait().await?;
                probe.stop().await;
                anyhow::ensure!(status.success(),"SSH authenticated control channel was not available");
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.map_err(|_| anyhow::anyhow!("SSH authentication check exceeded 15 seconds"))?;
    child.stop().await;
    result
}
struct Relays([tokio::task::AbortHandle; 2]);
impl Drop for Relays {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}
struct Child(Option<tokio::process::Child>);
impl Child {
    async fn stop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.start_kill();
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
    }
}
