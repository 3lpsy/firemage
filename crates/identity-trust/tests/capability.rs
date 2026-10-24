use firemage_identity_ssh::{Policy, TrustedHostKey};
use std::{os::unix::fs::PermissionsExt, path::PathBuf, process::Stdio, time::Duration};

#[tokio::test]
async fn real_sshd_advertises_capability_without_user_authentication() -> anyhow::Result<()> {
    check(false).await?;
    check(true).await
}

async fn check(certificate: bool) -> anyhow::Result<()> {
    let executable = std::env::var_os("FIREMAGE_TEST_SSHD")
        .map(PathBuf::from)
        .or_else(|| {
            ["/usr/sbin/sshd", "/usr/bin/sshd"]
                .into_iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
        })
        .ok_or_else(|| {
            anyhow::anyhow!("capability fixture requires openssh-server or FIREMAGE_TEST_SSHD")
        })?;
    let directory = tempfile::tempdir()?;
    let host = ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519)?;
    let path = directory.path().join("host");
    std::fs::write(&path, host.to_openssh(Default::default())?)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    drop(listener);
    let mut configuration = format!(
        "Port {}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile none\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nAuthorizedKeysFile none\nLogLevel DEBUG3\n",
        address.port(),
        path.display()
    );
    let ca = ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519)?;
    if certificate {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let mut builder = ssh_key::certificate::Builder::new(
            vec![7; 32],
            host.public_key().clone(),
            now - 1,
            now + 3600,
        )?;
        builder.cert_type(ssh_key::certificate::CertType::Host)?;
        builder.valid_principal("127.0.0.1")?;
        let cert = directory.path().join("host-cert.pub");
        std::fs::write(&cert, builder.sign(&ca)?.to_openssh()?)?;
        configuration.push_str(&format!("HostCertificate {}\n", cert.display()));
    }
    if let Some(prefix) = executable.parent().and_then(std::path::Path::parent) {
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
    let config = directory.path().join("sshd.conf");
    let log = directory.path().join("sshd.log");
    std::fs::write(&config, configuration)?;
    let mut server = tokio::process::Command::new(executable)
        .args(["-D", "-e", "-f"])
        .arg(config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log)?)
        .kill_on_drop(true)
        .spawn()?;
    let stream = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(stream) = tokio::net::TcpStream::connect(address).await {
                return anyhow::Ok(stream);
            }
            if let Some(status) = server.try_wait()? {
                anyhow::bail!("sshd exited {status}: {}", std::fs::read_to_string(&log)?);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    let public = host.public_key().to_bytes()?;
    let policy = Policy {
        binding_id: "11111111-1111-4111-8111-111111111111".into(),
        identity_id: "22222222-2222-4222-8222-222222222222".into(),
        purpose: firemage_managed_identity_types::IdentityPurpose::SshAuth,
        key: public.clone(),
        certificate: None,
        require_host_bound: true,
        host: "127.0.0.1".into(),
        users: vec!["git".into()],
        hosts: vec![TrustedHostKey {
            key: if certificate {
                ca.public_key().to_bytes()?
            } else {
                public
            },
            is_ca: certificate,
        }],
    };
    assert_eq!(
        firemage_identity_trust::probe_host_capability(stream, policy).await?,
        Some(true)
    );
    server.kill().await?;
    let log = std::fs::read_to_string(log)?;
    assert!(
        !log.contains("userauth-request"),
        "capability check submitted an authentication request: {log}"
    );
    Ok(())
}
