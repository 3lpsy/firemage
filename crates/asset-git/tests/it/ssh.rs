use crate::common;
use firemage_wire_assets::{AssetSourceAuth, AssetSshAuth, GitHostKeyPolicy, GitSourceOptions};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
struct Server {
    repository: PathBuf,
    public: String,
    input: Option<tokio::process::ChildStdin>,
    commands: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    authentications: Arc<std::sync::Mutex<Vec<String>>>,
}
impl russh::server::Handler for Server {
    type Error = russh::Error;
    async fn auth_publickey(
        &mut self,
        user: &str,
        key: &russh::keys::PublicKey,
    ) -> Result<russh::server::Auth, Self::Error> {
        self.authentications.lock().unwrap().push(user.into());
        Ok(
            if user == "git" && key.to_openssh().unwrap() == self.public {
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
        data: &[u8],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        self.commands.lock().unwrap().push(data.to_vec());
        session.channel_success(channel)?;
        if data == b"git-upload-pack '/stall'" {
            return Ok(());
        }
        let repository = if data == b"git-upload-pack '/child'" {
            self.repository.join("child")
        } else {
            self.repository.clone()
        };
        let mut child = tokio::process::Command::new("git")
            .arg("upload-pack")
            .arg(repository)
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
            let mut buffer = [0u8; 65536];
            loop {
                let count = output.read(&mut buffer).await.unwrap();
                if count == 0 {
                    break;
                }
                if handle
                    .data(channel, buffer[..count].to_vec())
                    .await
                    .is_err()
                {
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
        data: &[u8],
        _: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        self.input.as_mut().unwrap().write_all(data).await?;
        Ok(())
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_fetch_uses_key_passphrase_and_persistent_host_pin() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stalled_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stalled_port = stalled_listener.local_addr().unwrap().port();
    let port = listener.local_addr().unwrap().port();
    let url = format!("ssh://git@LOCALHOST:{port}/repository");
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let child = common::repository(&directory.path().join("child"));
    let child_commit = common::commit(&child, "pinned child contents\n");
    std::fs::write(
        directory.path().join(".gitmodules"),
        format!(
            "[submodule \"child\"]\npath = vendor/child\nurl = ssh://git@localhost:{port}/child\n"
        ),
    )
    .unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new(".gitmodules")).unwrap();
    index
        .add(&git2::IndexEntry {
            ctime: git2::IndexTime::new(0, 0),
            mtime: git2::IndexTime::new(0, 0),
            dev: 0,
            ino: 0,
            mode: 0o160000,
            uid: 0,
            gid: 0,
            file_size: 0,
            id: git2::Oid::from_str(&child_commit).unwrap(),
            flags: 0,
            flags_extended: 0,
            path: b"vendor/child".to_vec(),
        })
        .unwrap();
    index.write().unwrap();
    drop(index);
    let first = common::commit(&repo, "first\n");
    common::commit(&child, "newer child contents\n");
    let host =
        ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap();
    let private =
        ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap();
    let public = private.public_key().to_openssh().unwrap();
    let plaintext = private.to_openssh(Default::default()).unwrap().to_string();
    let encrypted = private
        .encrypt(&mut ssh_key::rand_core::OsRng, "fixture-passphrase")
        .unwrap()
        .to_openssh(Default::default())
        .unwrap()
        .to_string();
    let configuration = || russh::server::Config {
        keys: vec![
            russh::keys::decode_secret_key(&host.to_openssh(Default::default()).unwrap(), None)
                .unwrap(),
        ],
        ..Default::default()
    };
    let config = Arc::new(configuration());
    let mut stalled_config = configuration();
    stalled_config.keepalive_interval = Some(std::time::Duration::from_millis(200));
    stalled_config.keepalive_max = 100;
    let stalled_config = Arc::new(stalled_config);
    let repository = directory.path().to_path_buf();
    let commands = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = commands.clone();
    let authentications = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded_authentications = authentications.clone();
    let task = tokio::spawn(async move {
        loop {
            let (accepted, config) = tokio::select! {
                accepted = listener.accept() => (accepted, config.clone()),
                accepted = stalled_listener.accept() => (accepted, stalled_config.clone()),
            };
            let (socket, _) = accepted.unwrap();
            let handler = Server {
                repository: repository.clone(),
                public: public.clone(),
                input: None,
                commands: recorded.clone(),
                authentications: recorded_authentications.clone(),
            };
            tokio::spawn(async move {
                if let Ok(session) = russh::server::run_stream(config, socket, handler).await {
                    let _ = session.await;
                }
            });
        }
    });
    let auth = AssetSourceAuth {
        ssh: Some(AssetSshAuth {
            username: "git".into(),
            private_key_secret: "key".into(),
            passphrase_secret: Some("passphrase".into()),
            host_key: GitHostKeyPolicy::Tofu,
        }),
        ..Default::default()
    };
    let mut context = common::context(
        auth,
        BTreeMap::from([
            ("key".into(), encrypted),
            ("passphrase".into(), "fixture-passphrase".into()),
        ]),
        None,
    )
    .await;
    let trust = Arc::new(common::Trust(Default::default()));
    context.trust = trust.clone();
    let mut checkout = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        firemage_asset_git::fetch(
            url.clone(),
            Default::default(),
            context.clone(),
            tempfile::NamedTempFile::new().unwrap(),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(checkout.resolved_commit, first);
    let files = common::files(&mut checkout);
    assert_eq!(files["script.sh"], b"first\n");
    assert!(!files.contains_key("vendor/child/script.sh"));
    assert!(
        commands
            .lock()
            .unwrap()
            .iter()
            .all(|command| command.as_slice() != b"git-upload-pack '/child'")
    );
    assert!(trust.0.lock().unwrap().is_some());
    let parent_authentications = authentications.lock().unwrap().len();
    assert!(parent_authentications > 0);
    let mut checkout = firemage_asset_git::fetch(
        url.clone(),
        GitSourceOptions {
            submodules: true,
            ..Default::default()
        },
        context.clone(),
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .unwrap();
    let files = common::files(&mut checkout);
    assert_eq!(files["vendor/child/script.sh"], b"pinned child contents\n");
    assert!(files.contains_key("vendor/child/.git/config"));
    assert!(
        commands
            .lock()
            .unwrap()
            .iter()
            .any(|command| command.as_slice() == b"git-upload-pack '/child'")
    );
    let mut implicit_user = url::Url::parse(&url).unwrap();
    implicit_user.set_username("").unwrap();
    let mut checkout = firemage_asset_git::fetch(
        implicit_user.into(),
        GitSourceOptions {
            submodules: true,
            ..Default::default()
        },
        context.clone(),
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .unwrap();
    let files = common::files(&mut checkout);
    assert_eq!(files["vendor/child/script.sh"], b"pinned child contents\n");
    let configuration_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(configuration_file.path(), &files[".git/config"]).unwrap();
    let configuration = git2::Config::open(configuration_file.path()).unwrap();
    let origin = configuration.get_string("remote.origin.url").unwrap();
    assert_eq!(url::Url::parse(&origin).unwrap().username(), "git");
    for (suffix, expected) in [
        (
            "/team%20one/repository",
            "git-upload-pack '/team one/repository'",
        ),
        (
            "/~/relative%20repository",
            "git-upload-pack 'relative repository'",
        ),
    ] {
        let mut source = url::Url::parse(&url).unwrap();
        source.set_path(suffix);
        firemage_asset_git::fetch(
            source.into(),
            Default::default(),
            context.clone(),
            tempfile::NamedTempFile::new().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(
            commands.lock().unwrap().last().unwrap(),
            expected.as_bytes()
        );
    }
    for (path, expected) in [
        ("team/repo%20?#.git", "git-upload-pack 'team/repo%20?#.git'"),
        (
            "/team/repo%25?#.git",
            "git-upload-pack '/team/repo%25?#.git'",
        ),
    ] {
        let source =
            firemage_wire_assets::normalize_git_url(&format!("git@localhost:{path}")).unwrap();
        let mut source = url::Url::parse(&source).unwrap();
        source.set_port(Some(port)).unwrap();
        firemage_asset_git::fetch(
            source.into(),
            Default::default(),
            context.clone(),
            tempfile::NamedTempFile::new().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(
            commands.lock().unwrap().last().unwrap(),
            expected.as_bytes()
        );
    }
    let before = commands.lock().unwrap().len();
    for suffix in ["/bad%0Apath", "/bad%27path", "/bad%00path", "/bad%zzpath"] {
        let mut source = url::Url::parse(&url).unwrap();
        source.set_path(suffix);
        assert!(
            firemage_asset_git::fetch(
                source.into(),
                Default::default(),
                context.clone(),
                tempfile::NamedTempFile::new().unwrap()
            )
            .await
            .is_err()
        );
    }
    assert_eq!(commands.lock().unwrap().len(), before);
    std::fs::write(
        directory.path().join(".gitmodules"),
        format!(
            "[submodule \"child\"]\npath = vendor/child\nurl = ssh://other@localhost:{port}/child\n"
        ),
    )
    .unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new(".gitmodules")).unwrap();
    index.write().unwrap();
    drop(index);
    common::commit(&repo, "first\n");
    let before_auth = authentications.lock().unwrap().len();
    let error = firemage_asset_git::fetch(
        url.clone(),
        GitSourceOptions {
            submodules: true,
            ..Default::default()
        },
        context.clone(),
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .err()
    .unwrap();
    assert!(
        error.to_string().contains("cross-origin SSH submodule"),
        "{error}"
    );
    assert_eq!(
        authentications.lock().unwrap().len(),
        before_auth + parent_authentications
    );
    assert!(
        authentications
            .lock()
            .unwrap()
            .iter()
            .all(|user| user == "git")
    );
    {
        let observed_commands = commands.lock().unwrap();
        assert_eq!(
            observed_commands[before..],
            [b"git-upload-pack '/repository'".to_vec()]
        );
    }
    let rejected_key =
        ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap()
            .to_openssh(Default::default())
            .unwrap()
            .to_string();
    for (key, expected) in [
        (
            "fixture-sensitive-invalid-private-key".to_owned(),
            "invalid Git SSH private key or passphrase",
        ),
        (rejected_key, "Git SSH authentication failed"),
    ] {
        let mut auth = context.auth.clone();
        auth.ssh.as_mut().unwrap().passphrase_secret = None;
        let mut rejected = common::context(auth, BTreeMap::from([("key".into(), key)]), None).await;
        rejected.trust = trust.clone();
        let error = firemage_asset_git::fetch(
            url.clone(),
            Default::default(),
            rejected,
            tempfile::NamedTempFile::new().unwrap(),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.to_string(), expected);
        let chain = format!("{error:#}");
        assert!(chain.contains("libgit2 class"), "{chain}");
        assert!(!chain.contains("fixture-sensitive"), "{chain}");
    }
    let mut stalled_auth = context.auth.clone();
    stalled_auth.ssh.as_mut().unwrap().passphrase_secret = None;
    let mut stalled_context = common::context(
        stalled_auth,
        BTreeMap::from([("key".into(), plaintext)]),
        None,
    )
    .await;
    stalled_context.trust = trust.clone();
    stalled_context.maximum_duration = std::time::Duration::from_secs(2);
    let mut stalled_url = url::Url::parse(&url).unwrap();
    stalled_url.set_port(Some(stalled_port)).unwrap();
    stalled_url.set_path("/stall");
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(4),
        firemage_asset_git::fetch(
            stalled_url.into(),
            Default::default(),
            stalled_context,
            tempfile::NamedTempFile::new().unwrap(),
        ),
    )
    .await
    .expect("SSH fetch must enforce its operation deadline despite keepalives");
    assert_eq!(
        result.err().unwrap().to_string(),
        "Git fetch deadline exceeded"
    );
    assert_eq!(
        commands.lock().unwrap().last().unwrap().as_slice(),
        b"git-upload-pack '/stall'"
    );
    *trust.0.lock().unwrap() = Some("changed-host-key".into());
    let error = firemage_asset_git::fetch(
        url,
        Default::default(),
        context,
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.to_string(), "Git SSH host key verification failed");
    task.abort();
}
