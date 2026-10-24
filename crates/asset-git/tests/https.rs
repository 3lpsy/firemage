mod common;
use firemage_wire::{
    AssetBasicAuth, AssetHeaderValue, AssetSourceAuth, GitReference, GitSourceOptions,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetch_preserves_confined_long_symlink_targets() {
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let target = "a".repeat(101);
    std::fs::write(directory.path().join(&target), b"linked content").unwrap();
    std::os::unix::fs::symlink(&target, directory.path().join("shortcut")).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new(&target)).unwrap();
    index.add_path(std::path::Path::new("shortcut")).unwrap();
    index.write().unwrap();
    common::commit(&repo, "#!/bin/sh\n");
    let (url, ca, _, task) = server(directory.path().into()).await;
    let context = common::context(Default::default(), BTreeMap::new(), Some(ca)).await;
    let checkout = firemage_asset_git::fetch(
        url,
        Default::default(),
        context,
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await;
    task.abort();
    let checkout = checkout.unwrap();
    let extracted = tempfile::tempdir().unwrap();
    tar::Archive::new(checkout.file.as_file())
        .unpack(extracted.path())
        .unwrap();
    assert_eq!(
        std::fs::read_link(extracted.path().join("shortcut")).unwrap(),
        PathBuf::from(target)
    );
    assert_eq!(
        std::fs::read(extracted.path().join("shortcut")).unwrap(),
        b"linked content"
    );
}

const REMOTE_CANARY: &str = "fixture-remote-canary";

async fn fetch_error(url: String) -> anyhow::Error {
    let context = common::context(Default::default(), BTreeMap::new(), None).await;
    fetch_error_with(url, context).await
}

async fn fetch_error_with(url: String, context: firemage_asset_git::FetchContext) -> anyhow::Error {
    firemage_asset_git::fetch(
        url,
        Default::default(),
        context,
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .err()
    .unwrap()
}

async fn server(
    repository: PathBuf,
) -> (
    String,
    String,
    Arc<Mutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let ca = certificate.cert.pem();
    let config = tokio_rustls::rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.cert.der().clone()],
            tokio_rustls::rustls::pki_types::PrivateKeyDer::Pkcs8(
                certificate.key_pair.serialize_der().into(),
            ),
        )
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "https://localhost:{}/repository",
        listener.local_addr().unwrap().port()
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = requests.clone();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            let repository = repository.clone();
            let recorded = recorded.clone();
            tokio::spawn(async move {
                let mut stream = acceptor.accept(socket).await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                    assert!(head.len() < 65536);
                }
                let head = String::from_utf8(head).unwrap();
                recorded.lock().unwrap().push(head.clone());
                let length = head
                    .lines()
                    .filter_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .next()
                    .unwrap_or(0);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                if let Some(status) = head
                    .split_whitespace()
                    .nth(1)
                    .and_then(|path| path.strip_prefix("/status/"))
                    .and_then(|path| path.split('/').next())
                {
                    let body = "fixture-sensitive-response";
                    stream.write_all(format!("HTTP/1.1 {status} Rejected\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                    return;
                }
                let advertisement = head.starts_with("GET ");
                let path = head.split_whitespace().nth(1).unwrap().to_owned();
                if path.starts_with("/err/") {
                    let line = format!("ERR {REMOTE_CANARY}\n");
                    let data = format!(
                        "001e# service=git-upload-pack\n0000{:04x}{line}",
                        line.len() + 4
                    );
                    stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-git-upload-pack-advertisement\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).as_bytes()).await.unwrap();
                    return;
                }
                let repository = if head
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .starts_with("/child/")
                {
                    repository.join("child")
                } else {
                    repository
                };
                let mut command = tokio::process::Command::new("git");
                command.arg("upload-pack").arg("--stateless-rpc");
                if advertisement {
                    command.arg("--advertise-refs");
                }
                let mut child = command
                    .arg(repository)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap();
                let mut stdin = child.stdin.take().unwrap();
                stdin.write_all(&body).await.unwrap();
                drop(stdin);
                let output = child.wait_with_output().await.unwrap();
                assert!(output.status.success());
                let mut data = if advertisement {
                    b"001e# service=git-upload-pack\n0000".to_vec()
                } else {
                    Vec::new()
                };
                data.extend(output.stdout);
                // An unsupported pack version fails validation before libgit2 reads the pack.
                if path.starts_with("/corrupt/")
                    && let Some(start) = data.windows(4).position(|window| window == b"PACK")
                {
                    data[start + 7] = 9;
                }
                let kind = if advertisement {
                    "advertisement"
                } else {
                    "result"
                };
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-git-upload-pack-{kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",data.len()).as_bytes()).await.unwrap();
                stream.write_all(&data).await.unwrap();
            });
        }
    });
    (url, ca, requests, task)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn https_fetches_real_branches_tags_pins_and_authenticates_every_rpc() {
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let first = common::commit(&repo, "#!/bin/sh\necho first\n");
    repo.tag_lightweight(
        "v1",
        &repo
            .find_object(git2::Oid::from_str(&first).unwrap(), None)
            .unwrap(),
        false,
    )
    .unwrap();
    let (url, ca, requests, task) = server(directory.path().into()).await;
    let auth = AssetSourceAuth {
        basic: Some(AssetBasicAuth {
            username_secret: "user".into(),
            password_secret: "password".into(),
        }),
        headers: BTreeMap::from([(
            "x-token".into(),
            AssetHeaderValue {
                secret: "token".into(),
                prefix: String::new(),
            },
        )]),
        ..Default::default()
    };
    let context = common::context(
        auth,
        BTreeMap::from([
            ("user".into(), "fixture".into()),
            ("password".into(), "password".into()),
            ("token".into(), "custom-token".into()),
        ]),
        Some(ca),
    )
    .await;
    let mut checkout = firemage_asset_git::fetch(
        url.replacen("https://", "HTTPS://", 1),
        Default::default(),
        context.clone(),
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(checkout.resolved_commit, first);
    let files = common::files(&mut checkout);
    assert_eq!(files["script.sh"], b"#!/bin/sh\necho first\n");
    assert!(String::from_utf8_lossy(&files[".git/config"]).contains("[branch \"main\"]"));
    let second = common::commit(&repo, "#!/bin/sh\necho second\n");
    repo.branch(
        "release;v1",
        &repo
            .find_commit(git2::Oid::from_str(&second).unwrap())
            .unwrap(),
        false,
    )
    .unwrap();
    let semicolon_url = format!("{url};variant");
    let mut checkout = firemage_asset_git::fetch(
        semicolon_url.clone(),
        GitSourceOptions {
            reference: GitReference::Branch {
                name: "release;v1".into(),
            },
            submodules: false,
        },
        context.clone(),
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(checkout.resolved_commit, second);
    let files = common::files(&mut checkout);
    let configuration = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(configuration.path(), &files[".git/config"]).unwrap();
    let configuration = git2::Config::open(configuration.path()).unwrap();
    assert_eq!(
        configuration.get_string("remote.origin.url").unwrap(),
        semicolon_url
    );
    assert_eq!(
        configuration.get_string("branch.release;v1.merge").unwrap(),
        "refs/heads/release;v1"
    );
    assert_eq!(
        configuration
            .get_string("branch.release;v1.remote")
            .unwrap(),
        "origin"
    );
    assert_eq!(files[".git/HEAD"], b"ref: refs/heads/release;v1\n");
    for (reference, expected) in [
        (
            GitReference::Branch {
                name: "main".into(),
            },
            second,
        ),
        (GitReference::Tag { name: "v1".into() }, first.clone()),
        (
            GitReference::Commit {
                commit: first.clone(),
            },
            first,
        ),
    ] {
        let checkout = firemage_asset_git::fetch(
            url.clone(),
            GitSourceOptions {
                reference,
                submodules: false,
            },
            context.clone(),
            tempfile::NamedTempFile::new().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(checkout.resolved_commit, expected);
    }
    assert!(
        firemage_asset_git::fetch(
            url.clone(),
            GitSourceOptions {
                reference: GitReference::Branch {
                    name: "missing".into()
                },
                submodules: false
            },
            context.clone(),
            tempfile::NamedTempFile::new().unwrap()
        )
        .await
        .is_err()
    );
    for status in [401, 403, 404] {
        let mut source = url::Url::parse(&url).unwrap();
        source.set_path(&format!("/status/{status}"));
        let error = firemage_asset_git::fetch(
            source.into(),
            Default::default(),
            context.clone(),
            tempfile::NamedTempFile::new().unwrap(),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(
            error.to_string(),
            format!("Git server returned HTTP {status}")
        );
        let chain = format!("{error:#}");
        assert!(chain.contains("libgit2 class"), "{chain}");
        assert!(!chain.contains("fixture-sensitive-response"), "{chain}");
    }
    assert!(requests.lock().unwrap().len() >= 8);
    for request in requests.lock().unwrap().iter() {
        let request = request.to_ascii_lowercase();
        assert!(request.contains("authorization: basic "));
        assert!(request.contains("x-token: custom-token"));
    }
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submodules_are_opt_in_and_cross_origin_receives_no_parent_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let child = common::repository(&directory.path().join("child"));
    let child_commit = common::commit(&child, "child contents\n");
    let external = tempfile::tempdir().unwrap();
    let external_repo = common::repository(external.path());
    let external_commit = common::commit(&external_repo, "external contents\n");
    let (external_url, external_ca, external_requests, external_task) =
        server(external.path().into()).await;
    let external_url = external_url.replacen("https://", "HTTPS://", 1);
    let modules = format!(
        "[submodule \"local\"]\npath = vendor/local\nurl = ../child\n[submodule \"external\"]\npath = vendor/external\nurl = {external_url}\n"
    );
    std::fs::write(directory.path().join(".gitmodules"), modules).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new(".gitmodules")).unwrap();
    for (name, oid) in [
        ("vendor/local", child_commit),
        ("vendor/external", external_commit),
    ] {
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
                id: git2::Oid::from_str(&oid).unwrap(),
                flags: 0,
                flags_extended: 0,
                path: name.as_bytes().to_vec(),
            })
            .unwrap();
    }
    index.write().unwrap();
    drop(index);
    let pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:0000000000000000000000000000000000000000000000000000000000000000\nsize 123456\n";
    common::commit(&repo, pointer);
    let (url, ca, requests, task) = server(directory.path().into()).await;
    let auth = AssetSourceAuth {
        headers: BTreeMap::from([(
            "authorization".into(),
            AssetHeaderValue {
                secret: "token".into(),
                prefix: "Bearer ".into(),
            },
        )]),
        ..Default::default()
    };
    let context = common::context(
        auth,
        BTreeMap::from([("token".into(), "parent-token".into())]),
        Some(format!("{ca}\n{external_ca}")),
    )
    .await;
    let mut checkout = firemage_asset_git::fetch(
        url.clone(),
        Default::default(),
        context.clone(),
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .unwrap();
    let files = common::files(&mut checkout);
    assert!(!files.contains_key("vendor/local/script.sh"));
    assert!(external_requests.lock().unwrap().is_empty());
    assert_eq!(files["script.sh"], pointer.as_bytes());
    let mut checkout = firemage_asset_git::fetch(
        url,
        GitSourceOptions {
            submodules: true,
            ..Default::default()
        },
        context,
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .unwrap();
    let files = common::files(&mut checkout);
    assert_eq!(files["vendor/local/script.sh"], b"child contents\n");
    assert_eq!(files["vendor/external/script.sh"], b"external contents\n");
    assert!(files.contains_key("vendor/local/.git/config"));
    assert!(requests.lock().unwrap().iter().all(|request| {
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer parent-token")
    }));
    assert!(!external_requests.lock().unwrap().is_empty());
    assert!(
        external_requests
            .lock()
            .unwrap()
            .iter()
            .all(|request| !request.to_ascii_lowercase().contains("authorization:"))
    );
    task.abort();
    external_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn last_pack_object_larger_than_one_inflate_pass_is_accepted() {
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let content = "#!/bin/sh\n".to_owned() + &"echo compressible\n".repeat(4096);
    common::commit(&repo, &content);
    let (url, ca, _, task) = server(directory.path().into()).await;
    let context = common::context(Default::default(), BTreeMap::new(), Some(ca)).await;
    let mut checkout = firemage_asset_git::fetch(
        url,
        Default::default(),
        context,
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        common::files(&mut checkout)["script.sh"],
        content.as_bytes()
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compressed_and_repeated_blob_contents_are_limited_before_checkout() {
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let (url, ca, _, task) = server(directory.path().into()).await;
    let mut context = common::context(Default::default(), BTreeMap::new(), Some(ca)).await;
    context.maximum_bytes = 128 * 1024;
    common::commit(&repo, &"x".repeat(1024 * 1024));
    assert!(
        firemage_asset_git::fetch(
            url,
            Default::default(),
            context,
            tempfile::NamedTempFile::new().unwrap()
        )
        .await
        .is_err()
    );
    task.abort();
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let blob = vec![b'x'; 48 * 1024];
    let mut index = repo.index().unwrap();
    for name in ["one", "two", "three"] {
        std::fs::write(directory.path().join(name), &blob).unwrap();
        index.add_path(std::path::Path::new(name)).unwrap();
    }
    index.write().unwrap();
    drop(index);
    common::commit(&repo, "small");
    let (url, ca, _, task) = server(directory.path().into()).await;
    let mut context = common::context(Default::default(), BTreeMap::new(), Some(ca)).await;
    context.maximum_bytes = 128 * 1024;
    let error = firemage_asset_git::fetch(
        url,
        Default::default(),
        context,
        tempfile::NamedTempFile::new().unwrap(),
    )
    .await
    .err()
    .unwrap();
    assert!(
        error.to_string().contains("expanded Git checkout exceeds"),
        "{error}"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gitmodules_cannot_read_host_files_during_checkout() {
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    let first = common::commit(&repo, "parent\n");
    let sentinel = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        sentinel.path(),
        "[submodule \"child\"]\npath = child\nurl = https://example.test/host-only-marker\n",
    )
    .unwrap();
    let (url, ca, _, task) = server(directory.path().into()).await;
    let context = common::context(Default::default(), BTreeMap::new(), Some(ca)).await;
    for (contents, mode, expected) in [
        (
            format!("[include]\npath = \"{}\"\n", sentinel.path().display()),
            0o100644,
            "Git .gitmodules includes are not allowed",
        ),
        (
            format!(
                "\u{feff}\t[InClUdEIf \"gitdir:**\"]\r\n\tpath = \\\r\n\"{}\"\r\n",
                sentinel.path().display()
            ),
            0o100644,
            "Git .gitmodules includes are not allowed",
        ),
        (
            sentinel.path().to_string_lossy().into_owned(),
            0o120000,
            "Git .gitmodules must be a regular file",
        ),
    ] {
        // Build the committed tree directly; normal Git index writers reject .gitmodules symlinks.
        let mut builder = repo.treebuilder(None).unwrap();
        builder
            .insert(".gitmodules", repo.blob(contents.as_bytes()).unwrap(), mode)
            .unwrap();
        builder
            .insert("child", git2::Oid::from_str(&first).unwrap(), 0o160000)
            .unwrap();
        let tree = repo.find_tree(builder.write().unwrap()).unwrap();
        let signature = git2::Signature::now("Fixture", "fixture@example.test").unwrap();
        let parent = repo.head().unwrap().peel_to_commit().unwrap();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            "untrusted metadata",
            &tree,
            &[&parent],
        )
        .unwrap();
        for submodules in [false, true] {
            let error = firemage_asset_git::fetch(
                url.clone(),
                GitSourceOptions {
                    submodules,
                    ..Default::default()
                },
                context.clone(),
                tempfile::NamedTempFile::new().unwrap(),
            )
            .await
            .err()
            .expect("untrusted .gitmodules must fail before checkout");
            assert_eq!(error.to_string(), expected);
        }
    }
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_fetches_name_local_causes_without_remote_text() {
    let directory = tempfile::tempdir().unwrap();
    let repo = common::repository(directory.path());
    common::commit(&repo, "#!/bin/sh\n");
    let (url, ca, _, task) = server(directory.path().into()).await;
    let context = common::context(Default::default(), BTreeMap::new(), Some(ca)).await;
    let mut corrupt = url::Url::parse(&url).unwrap();
    corrupt.set_path("/corrupt/repository");
    let error = fetch_error_with(corrupt.into(), context.clone()).await;
    assert_eq!(
        error.to_string(),
        "Git fetch failed: pack validation: Git pack version or object limit"
    );
    // libgit2 may quote server-sent ERR lines; only its class and code are kept.
    let mut rejected = url::Url::parse(&url).unwrap();
    rejected.set_path("/err/repository");
    let error = fetch_error_with(rejected.into(), context).await;
    let chain = format!("{error:#} {error:?}");
    assert!(!chain.contains(REMOTE_CANARY), "{chain}");
    assert!(chain.contains("libgit2 class"), "{chain}");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unreachable_sources_keep_their_query_out_of_the_error() {
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let error = fetch_error(format!(
        "https://localhost:{port}/repository?token=fixture-query-secret"
    ))
    .await;
    assert_eq!(
        error.to_string(),
        "Git fetch failed: HTTPS connection failed"
    );
    let chain = format!("{error:#} {error:?}");
    assert!(!chain.contains("fixture-query-secret"), "{chain}");
    assert!(!chain.contains("firemage-https"), "{chain}");
}
