use firemage_identity_ssh::{KeyLoad, Policy, SshWorker, TrustedHostKey};
use firemage_managed_identity_types::{CertificateInfo, IdentityPurpose};
use ssh_key::{Algorithm, PrivateKey};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub async fn fixture() -> anyhow::Result<()> {
    run(false).await?;
    run(true).await
}
async fn run(host_certificate: bool) -> anyhow::Result<()> {
    let executable = std::env::var_os("FIREMAGE_TEST_SSHD")
        .map(PathBuf::from)
        .or_else(|| {
            ["/usr/sbin/sshd", "/usr/bin/sshd"]
                .into_iter()
                .map(PathBuf::from)
                .find(|path| path.is_file())
        })
        .ok_or_else(|| {
            anyhow::anyhow!("SSH protocol fixture requires openssh-server or FIREMAGE_TEST_SSHD")
        })?;
    let directory = tempfile::tempdir()?;
    let key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519)?;
    let ca = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519)?;
    let host = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let mut certificate = ssh_key::certificate::Builder::new(
        vec![4; 32],
        key.public_key().clone(),
        now - 1,
        now + 600,
    )?;
    certificate.valid_principal("developer")?;
    let certificate = certificate.sign(&ca)?;
    let host_ca = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519)?;
    let mut host_cert = ssh_key::certificate::Builder::new(
        vec![7; 32],
        host.public_key().clone(),
        now - 1,
        now + 600,
    )?;
    host_cert.cert_type(ssh_key::certificate::CertType::Host)?;
    host_cert.valid_principal("127.0.0.1")?;
    let host_cert = host_cert.sign(&host_ca)?;
    let username = std::env::var("USER").unwrap_or_else(|_| "claude".into());
    anyhow::ensure!(
        username
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || value == b'-' || value == b'_'),
        "invalid fixture username"
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    for (name, bytes) in [
        (
            "host",
            host.to_openssh(ssh_key::LineEnding::LF)?
                .as_bytes()
                .to_vec(),
        ),
        ("ca.pub", ca.public_key().to_openssh()?.into_bytes()),
        ("key.pub", key.public_key().to_openssh()?.into_bytes()),
        ("key-cert.pub", certificate.to_openssh()?.into_bytes()),
        ("principals", b"developer\n".to_vec()),
        ("host-cert.pub", host_cert.to_openssh()?.into_bytes()),
        (
            "banner",
            b"Authenticated to forge.example.test using \"publickey\".\n".to_vec(),
        ),
        (
            "known_hosts",
            if host_certificate {
                format!(
                    "@cert-authority 127.0.0.1 {}\n",
                    host_ca.public_key().to_openssh()?
                )
            } else {
                format!("127.0.0.1 {}\n", host.public_key().to_openssh()?)
            }
            .into_bytes(),
        ),
    ] {
        let path = directory.path().join(name);
        std::fs::write(&path, bytes)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let path = |name: &str| directory.path().join(name).display().to_string();
    let mut configuration = format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile none\nUsePAM no\nStrictModes no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nAuthenticationMethods publickey\nAuthorizedKeysFile none\nTrustedUserCAKeys {}\nAuthorizedPrincipalsFile {}\nLogLevel DEBUG3\n",
        path("host"),
        path("ca.pub"),
        path("principals")
    );
    configuration.push_str(&format!("Banner {}\n", path("banner")));
    if host_certificate {
        configuration.push_str(&format!("HostCertificate {}\n", path("host-cert.pub")));
    }
    if let Some(prefix) = executable.parent().and_then(Path::parent) {
        for (name, option) in [
            ("sshd-session", "SshdSessionPath"),
            ("sshd-auth", "SshdAuthPath"),
        ] {
            let helper = prefix.join("libexec/openssh").join(name);
            if helper.exists() {
                configuration.push_str(&format!("{option} {}\n", helper.display()));
            }
        }
    }
    std::fs::write(directory.path().join("sshd.conf"), configuration)?;
    let child = Command::new(&executable)
        .args(["-D", "-e", "-f"])
        .arg(directory.path().join("sshd.conf"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(directory.path().join("server.log"))?)
        .spawn()?;
    let mut server = firemage_worker_sandbox::WorkerProcess { child, relay: None };
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                break;
            }
            if let Some(status) = server.try_wait()? {
                anyhow::bail!("fixture sshd exited: {status}");
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        anyhow::Ok(())
    })
    .await??;
    let mut policy = Policy {
        identity_id: "00000000-0000-4000-8000-000000000001".into(),
        binding_id: "00000000-0000-4000-8000-000000000002".into(),
        purpose: IdentityPurpose::SshAuth,
        key: certificate.to_bytes()?,
        certificate: Some(CertificateInfo {
            kind: "ssh_user".into(),
            subject: String::new(),
            issuer: String::new(),
            serial: "0".into(),
            valid_after: (now - 1) as i64,
            valid_before: (now + 600) as i64,
            principals: vec!["developer".into()],
            critical_options: vec![],
        }),
        require_host_bound: true,
        host: "127.0.0.1".into(),
        users: vec![username.clone()],
        hosts: vec![TrustedHostKey {
            key: if host_certificate {
                host_ca.public_key().to_bytes()?
            } else {
                host.public_key().to_bytes()?
            },
            is_ca: host_certificate,
        }],
    };
    for strict in [true, false] {
        policy.require_host_bound = strict;
        let worker = SshWorker::launch(
            unsafe { libc::geteuid() },
            unsafe { libc::getegid() },
            "fixture-ssh-auth".into(),
            vec![KeyLoad {
                private_key: key.to_openssh(ssh_key::LineEnding::LF)?.to_string().into(),
                policies: vec![policy.clone()],
            }],
        )
        .await?;
        let checked = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        firemage_identity_ssh::check_ssh(&worker, &policy, checked).await?;
        let socket = directory.path().join("agent.sock");
        let listener = tokio::net::UnixListener::bind(&socket)?;
        let relay_worker = worker.clone();
        let binding = policy.binding_id.clone();
        let relay = tokio::spawn(async move {
            loop {
                let (mut client, _) = listener.accept().await?;
                let mut upstream = relay_worker.connect(&binding).await?;
                tokio::spawn(async move {
                    tokio::io::copy_bidirectional(&mut client, &mut upstream).await
                });
            }
            #[allow(unreachable_code)]
            anyhow::Ok(())
        });
        let projection = firemage_guest_control_protocol::CredentialProjection {
            binding: policy.binding_id.parse()?,
            alias: "fixture".into(),
            user: username.clone(),
            public_key: key.public_key().to_openssh()?,
            certificate: Some(certificate.to_openssh()?),
            known_hosts: std::fs::read_to_string(directory.path().join("known_hosts"))?,
            host: Some("127.0.0.1".into()),
            port: 22,
            ssh_transport: Some(format!("127.0.0.1:{port}").parse()?),
            remote_user: Some(username.clone()),
            require_host_bound: strict,
            configure_git: false,
        };
        std::fs::write(
            directory.path().join("config"),
            projection.ssh_configuration(directory.path().to_str().unwrap())?,
        )?;
        let mut ssh = tokio::process::Command::new("ssh");
        ssh.arg("-F")
            .arg(directory.path().join("config"))
            .args([
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=3",
                "fixture",
                "true",
            ])
            .env_remove("SSH_AUTH_SOCK");
        let output = tokio::time::timeout(Duration::from_secs(5), ssh.output()).await??;
        worker.stop().await;
        relay.abort();
        let _ = relay.await;
        let _ = std::fs::remove_file(&socket);
        anyhow::ensure!(
            output.status.success(),
            "real SSH certificate authentication strict={strict} failed: {}; server: {}",
            String::from_utf8_lossy(&output.stderr),
            std::fs::read_to_string(directory.path().join("server.log"))?
        );
    }
    std::fs::write(directory.path().join("principals"), b"not-permitted\n")?;
    policy.require_host_bound = true;
    let worker = SshWorker::launch(
        unsafe { libc::geteuid() },
        unsafe { libc::getegid() },
        "fixture-denied-auth".into(),
        vec![KeyLoad {
            private_key: key.to_openssh(ssh_key::LineEnding::LF)?.to_string().into(),
            policies: vec![policy.clone()],
        }],
    )
    .await?;
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    anyhow::ensure!(
        firemage_identity_ssh::check_ssh(&worker, &policy, stream)
            .await
            .is_err(),
        "forged server banner must not imply successful authentication"
    );
    worker.stop().await;
    println!(
        "real sshd strict/opt-out certificate auth, mapped principals, host_certificate={host_certificate}, and forged banner rejection passed"
    );
    Ok(())
}
