#![cfg(test)]
#![allow(unsafe_code)]
mod ssh_auth;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_identity_import::{ImportRequest, Importer};
use firemage_identity_ssh::{KeyLoad, Policy, SshWorker};
use firemage_managed_identity_types::{IdentityPurpose, KeyAlgorithm, UnlockMode};
use std::{path::Path, time::Duration};

fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--internal-identity-import-worker") => {
            return firemage_identity_import::run_inherited();
        }
        Some("--internal-identity-ssh-worker") => return firemage_identity_ssh::run_inherited(),
        _ => {}
    }
    let args = firemage_identity_test_support::Arguments::from_args();
    firemage_identity_test_support::run(
        &args,
        // Requires a passwd entry for the test user; OpenSSH signing refuses an unknown uid.
        vec![
            firemage_identity_test_support::trial("confined_ssh_git_protocols", run_fixture)
                .with_ignored_flag(true),
        ],
    )
    .exit();
}

fn run_fixture() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(60), async {
                confined_git().await?;
                ssh_auth::fixture().await
            })
            .await?
        })
}

async fn git(directory: &Path, socket: &Path, arguments: &[&str]) -> anyhow::Result<()> {
    let output = tokio::process::Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .env("SSH_AUTH_SOCK", socket)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .await?;
    anyhow::ensure!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

async fn confined_git() -> anyhow::Result<()> {
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    anyhow::ensure!(
        uid > 0 && gid > 0,
        "run the confined credential fixture as a non-root user"
    );
    let imported = Importer::new(uid, gid)?
        .import(&ImportRequest {
            replace_certificate: false,
            purpose: IdentityPurpose::GitSigning,
            unlock_mode: UnlockMode::Managed,
            private_key_base64: None,
            passphrase: String::new().into(),
            certificate_base64: None,
            generate: Some(KeyAlgorithm::Ed25519),
            csr_subject: None,
        })
        .await?;
    let private = zeroize::Zeroizing::new(STANDARD.decode(imported.canonical_key_base64.expose())?);
    let public = ssh_key::PublicKey::from_openssh(&imported.public_key)?;
    let binding = "00000000-0000-4000-8000-000000000002";
    let worker = SshWorker::launch(
        uid,
        gid,
        "fixture-git".into(),
        vec![KeyLoad {
            private_key: String::from_utf8(private.to_vec())?.into(),
            policies: vec![Policy {
                binding_id: binding.into(),
                identity_id: "00000000-0000-4000-8000-000000000001".into(),
                purpose: IdentityPurpose::GitSigning,
                key: public.to_bytes()?,
                certificate: None,
                require_host_bound: true,
                host: String::new(),
                users: vec![],
                hosts: vec![],
            }],
        }],
    )
    .await?;
    let other_binding = "00000000-0000-4000-8000-000000000003";
    let other = SshWorker::launch(
        uid,
        gid,
        "fixture-other-vm".into(),
        vec![KeyLoad {
            private_key: String::from_utf8(private.to_vec())?.into(),
            policies: vec![Policy {
                binding_id: other_binding.into(),
                identity_id: "00000000-0000-4000-8000-000000000001".into(),
                purpose: IdentityPurpose::GitSigning,
                key: public.to_bytes()?,
                certificate: None,
                require_host_bound: true,
                host: String::new(),
                users: vec![],
                hosts: vec![],
            }],
        }],
    )
    .await?;
    anyhow::ensure!(
        worker.connect(other_binding).await.is_err() && other.connect(binding).await.is_err(),
        "credential binding crossed VM groups"
    );
    drop(private);
    drop(imported);
    let directory = tempfile::tempdir()?;
    let socket = directory.path().join("agent.sock");
    let listener = tokio::net::UnixListener::bind(&socket)?;
    let server_worker = worker.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut client, _) = listener.accept().await?;
            let mut upstream = server_worker.connect(binding).await?;
            tokio::spawn(
                async move { tokio::io::copy_bidirectional(&mut client, &mut upstream).await },
            );
        }
        #[allow(unreachable_code)]
        anyhow::Ok(())
    });
    std::fs::write(directory.path().join("key.pub"), public.to_openssh()?)?;
    std::fs::write(
        directory.path().join("allowed"),
        format!("fixture@example.test {}\n", public.to_openssh()?),
    )?;
    git(directory.path(), &socket, &["init", "-q"]).await?;
    for (key, value) in [
        ("user.name", "Credential fixture"),
        ("user.email", "fixture@example.test"),
        ("gpg.format", "ssh"),
        ("user.signingkey", "key.pub"),
        ("gpg.ssh.allowedSignersFile", "allowed"),
    ] {
        git(directory.path(), &socket, &["config", key, value]).await?;
    }
    git(
        directory.path(),
        &socket,
        &["commit", "--allow-empty", "-S", "-m", "credential fixture"],
    )
    .await?;
    git(directory.path(), &socket, &["verify-commit", "HEAD"]).await?;
    git(
        directory.path(),
        &socket,
        &["tag", "-s", "fixture", "-m", "credential tag fixture"],
    )
    .await?;
    git(directory.path(), &socket, &["verify-tag", "fixture"]).await?;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut live = worker.connect(binding).await?;
    live.write_u32(1).await?;
    live.write_u8(11).await?;
    let size = live.read_u32().await?;
    let mut response = vec![0; size as usize];
    live.read_exact(&mut response).await?;
    anyhow::ensure!(
        response.first() == Some(&12),
        "agent identities response missing"
    );
    tokio::join!(worker.stop(), worker.stop());
    let closed = tokio::time::timeout(Duration::from_secs(2), live.read_u8()).await?;
    anyhow::ensure!(
        closed.is_err(),
        "revoke left an established SSH agent socket usable"
    );
    firemage_identity_ssh::check_git(&other, other_binding, &public).await?;
    other.stop().await;
    anyhow::ensure!(
        !worker.is_alive() && worker.connect(binding).await.is_err(),
        "revoked worker remains available"
    );
    server.abort();
    let _ = server.await;
    println!("confined importer, SSH worker, Git commit/tag signing, and concurrent stop passed");
    Ok(())
}
