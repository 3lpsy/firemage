use super::fixture;
use firemage_wire::{
    AssetSourceAuth, AssetSourceKind, AssetSshAuth, FileAssetGitImport, GitHostKeyPolicy,
    OutboundConnection, RemoteResourceSource,
};
use std::{path::Path, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct GitSession {
    repository: std::path::PathBuf,
    public_key: String,
    input: Option<tokio::process::ChildStdin>,
}

impl russh::server::Handler for GitSession {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: &russh::keys::PublicKey,
    ) -> Result<russh::server::Auth, Self::Error> {
        Ok(
            if user == "git" && key.to_openssh().unwrap() == self.public_key {
                russh::server::Auth::Accept
            } else {
                russh::server::Auth::reject()
            },
        )
    }

    async fn channel_open_session(
        &mut self,
        _: russh::Channel<russh::server::Msg>,
        reply: russh::server::ChannelOpenHandle,
        _: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: russh::ChannelId,
        command: &[u8],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        assert_eq!(command, b"git-upload-pack '/repository'");
        session.channel_success(channel)?;
        let mut child = tokio::process::Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .arg("upload-pack")
            .arg(&self.repository)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        self.input = child.stdin.take();
        let mut output = child.stdout.take().unwrap();
        let handle = session.handle();
        tokio::spawn(async move {
            let mut bytes = [0; 65536];
            loop {
                let count = output.read(&mut bytes).await.unwrap();
                if count == 0 {
                    break;
                }
                if handle.data(channel, bytes[..count].to_vec()).await.is_err() {
                    return;
                }
            }
            let status = child.wait().await.unwrap();
            let _ = handle
                .exit_status_request(channel, status.code().unwrap_or(1) as u32)
                .await;
            let _ = handle.eof(channel).await;
            let _ = handle.close(channel).await;
        });
        Ok(())
    }

    async fn data(
        &mut self,
        _: russh::ChannelId,
        bytes: &[u8],
        _: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        self.input.as_mut().unwrap().write_all(bytes).await?;
        Ok(())
    }
}

fn git(repository: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(repository)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn commit(repository: &Path, contents: &str) -> String {
    std::fs::write(repository.join("contents.txt"), contents).unwrap();
    git(repository, &["add", "contents.txt"]);
    git(repository, &["commit", "-m", "fixture"]);
    git(repository, &["rev-parse", "HEAD"])
}

fn key() -> ssh_key::PrivateKey {
    ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_git_import_and_refresh_retain_staging_directory_until_publication_or_cleanup() {
    let (directory, mut runtime, owner, _) = fixture().await;
    runtime.config.outbound_private_hosts = Some(vec!["127.0.0.1".into()]);
    let repository = directory.path().join("repository");
    std::fs::create_dir(&repository).unwrap();
    git(
        &repository,
        &["init", "--template=", "--initial-branch=main"],
    );
    let first = commit(&repository, "first checkout\n");
    let private = key();
    let public_key = private.public_key().to_openssh().unwrap();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(
            &owner,
            "git-key",
            &private.to_openssh(Default::default()).unwrap(),
        )
        .await
        .unwrap();
    let config = Arc::new(russh::server::Config {
        keys: vec![
            russh::keys::decode_secret_key(&key().to_openssh(Default::default()).unwrap(), None)
                .unwrap(),
        ],
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ssh://git@{}/repository", listener.local_addr().unwrap());
    let served = repository.clone();
    let _server = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let config = config.clone();
            let handler = GitSession {
                repository: served.clone(),
                public_key: public_key.clone(),
                input: None,
            };
            sessions.spawn(async move {
                if let Ok(session) = russh::server::run_stream(config, socket, handler).await {
                    let _ = session.await;
                }
            });
        }
    }));
    let source = RemoteResourceSource {
        url,
        sha256: None,
        connection: OutboundConnection::direct(),
        auth: AssetSourceAuth {
            ssh: Some(AssetSshAuth {
                username: "git".into(),
                private_key_secret: "git-key".into(),
                passphrase_secret: None,
                host_key: GitHostKeyPolicy::Tofu,
            }),
            ..Default::default()
        },
        git: Some(Default::default()),
        resolved_commit: None,
    };
    assert!(!runtime.config.asset_dir().exists());
    let asset = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        runtime.assets().import_git_asset(
            &owner,
            FileAssetGitImport {
                alias: "first-git".into(),
                url: source.url.clone(),
                connection: source.connection.clone(),
                auth: source.auth.clone(),
                git: source.git.clone().unwrap(),
            },
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(runtime.config.asset_dir().is_dir());
    assert_eq!(asset.source_kind, AssetSourceKind::Git);
    assert_eq!(asset.resolved_commit.as_deref(), Some(first.as_str()));
    assert!(
        !runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        firemage_queries::asset_host_keys(&runtime.db, &owner, &asset.id)
            .await
            .unwrap()
            .len(),
        1
    );

    let fetched = runtime
        .assets()
        .fetch_staged(&owner, &asset.id, source, None, false, None)
        .await
        .unwrap();
    let temporary = fetched.download.file.path().to_owned();
    let stored_temporary = runtime
        .config
        .asset_dir()
        .join(temporary.file_name().unwrap());
    // Occupy reusable descriptors before resolving the staging path returned by fetch.
    let _unrelated: Vec<_> = (0..16)
        .map(|_| std::fs::File::open("/dev/null").unwrap())
        .collect();
    assert!(
        temporary.is_file(),
        "staging directory descriptor must survive fetch"
    );
    assert!(stored_temporary.is_file());
    drop(fetched);
    assert!(
        !stored_temporary.exists(),
        "abandoned fetch must unlink its temporary before closing the directory"
    );

    let second = commit(&repository, "refreshed checkout\n");
    let refreshed = runtime
        .assets()
        .refresh_file_asset(&owner, &asset.id)
        .await
        .unwrap();
    assert_eq!(refreshed.resolved_commit.as_deref(), Some(second.as_str()));
    assert_ne!(refreshed.sha256, asset.sha256);
    assert!(
        !runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        std::fs::read_dir(runtime.config.asset_dir())
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .as_encoded_bytes()
                .starts_with(b".import-"))
    );
}
