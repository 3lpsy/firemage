#[test]
fn redirects_allow_release_handoffs_but_reject_downgrades_credentials_and_private_targets() {
    use crate::download::redirect_target;
    let strict = firemage_outbound::PublicResolver::default();
    let origin = reqwest::Url::parse("https://example.com/releases/kernel").unwrap();
    let target = redirect_target(
        &origin,
        "https://cdn.example.com/assets/kernel?signature=value",
        0,
        &strict,
    )
    .unwrap();
    assert_eq!(target.host_str(), Some("cdn.example.com"));
    assert_eq!(
        redirect_target(&target, "../vmlinux", 1, &strict)
            .unwrap()
            .as_str(),
        "https://cdn.example.com/vmlinux"
    );
    for location in [
        "http://example.com/kernel",
        "https://user:password@example.com/kernel",
        "https://example.com/kernel#fragment",
        "https://127.0.0.1/kernel",
        "https://10.0.0.1/kernel",
        "https://100.64.0.1/kernel",
        "https://169.254.169.254/kernel",
        "https://[::1]/kernel",
        "https://[::ffff:127.0.0.1]/kernel",
        "//192.168.1.1/kernel",
    ] {
        assert!(
            redirect_target(&origin, location, 0, &strict).is_err(),
            "{location}"
        );
    }
    let mut current = origin.clone();
    for followed in 0..5 {
        current = redirect_target(&current, "/next", followed, &strict).unwrap();
    }
    assert!(redirect_target(&current, "/sixth", 5, &strict).is_err());
    let allowlisted = firemage_outbound::PublicResolver::new(&["10.0.0.1".into()]);
    redirect_target(&origin, "https://10.0.0.1/kernel", 0, &allowlisted).unwrap();
    assert!(redirect_target(&origin, "https://10.0.0.2/kernel", 0, &allowlisted).is_err());
}

// Every hop resolves through the allowlist before its addresses are pinned.
#[tokio::test]
async fn hops_pin_private_addresses_only_for_allowlisted_hosts() {
    use crate::download::pinned_policy;
    use firemage_outbound::PublicResolver;
    let policy = firemage_outbound::ClientPolicy::default();
    let url = |text: &str| reqwest::Url::parse(text).unwrap();
    let strict = PublicResolver::default();
    for hop in ["https://localhost/kernel", "https://10.0.0.5/kernel"] {
        assert!(
            pinned_policy(&url(hop), &policy, &strict).await.is_err(),
            "{hop}"
        );
    }
    let allowlisted = PublicResolver::new(&["localhost".into(), "10.0.0.5".into()]);
    let pinned = pinned_policy(&url("https://localhost/kernel"), &policy, &allowlisted)
        .await
        .unwrap();
    assert!(
        pinned.resolved["localhost"]
            .iter()
            .all(|address| address.ip().is_loopback())
    );
    let pinned = pinned_policy(&url("https://10.0.0.5:8443/kernel"), &policy, &allowlisted)
        .await
        .unwrap();
    assert_eq!(
        pinned.resolved["10.0.0.5"],
        ["10.0.0.5:8443".parse::<std::net::SocketAddr>().unwrap()]
    );
    let globbed = PublicResolver::new(&["*.localhost".into()]);
    assert!(
        pinned_policy(&url("https://localhost/kernel"), &policy, &globbed)
            .await
            .is_err()
    );
}

async fn response(bytes: &'static [u8]) -> reqwest::Response {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        socket.write_all(bytes).await.unwrap();
    });
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://{address}/file"))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn downloads_stream_verify_and_publish_without_overwrite() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let catalog = crate::Directory::open(root.path(), 0, 8).unwrap();
    let hash = hex::encode(Sha256::digest(b"content"));
    let result = crate::download::save_response(&catalog,
        response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\ncon\r\n4\r\ntent\r\n0\r\n\r\n").await,
        Some(&hash.to_uppercase())).await.unwrap();
    assert_eq!(result.size_bytes, 7);
    assert_eq!(result.sha256, hash);
    assert_eq!(std::fs::read(result.file.path()).unwrap(), b"content");
    catalog.publish("asset", result.file).unwrap();
    assert!(catalog.upload("asset", b"changed").is_err());
    let result = crate::download::save_response(
        &catalog,
        response(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await,
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.size_bytes, 0);
}

#[tokio::test]
async fn oversized_or_unverified_downloads_remove_partial_files() {
    let root = tempfile::tempdir().unwrap();
    let catalog = crate::Directory::open(root.path(), 0, 4).unwrap();
    for data in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nlarge"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nbig\r\n3\r\nger\r\n0\r\n\r\n"
            [..],
    ] {
        assert!(
            crate::download::save_response(&catalog, response(data).await, None)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }
    assert!(
        crate::download::save_response(
            &catalog,
            response(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndata").await,
            Some(&"0".repeat(64))
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    assert!(
        catalog
            .download("https://127.0.0.1/file", None)
            .await
            .is_err()
    );
    assert!(catalog.download("file:///etc/passwd", None).await.is_err());
    assert!(
        catalog
            .download("https://example.com/file", Some("invalid"))
            .await
            .is_err()
    );
}

#[test]
fn replace_swaps_existing_files_in_place_and_never_creates_new_names() {
    let root = tempfile::tempdir().unwrap();
    let catalog = crate::Directory::open(root.path(), 0, 8).unwrap();
    assert!(catalog.overwrite("missing", b"data").is_err());
    catalog.upload("asset", b"before").unwrap();
    assert!(catalog.overwrite("asset", b"too large").is_err());
    catalog.overwrite("asset", b"after").unwrap();
    assert_eq!(std::fs::read(root.path().join("asset")).unwrap(), b"after");
    // An existing file above the current limit can still be replaced by a compliant one.
    std::fs::write(root.path().join("asset"), b"oversized!").unwrap();
    catalog.overwrite("asset", b"fits").unwrap();
    assert_eq!(std::fs::read(root.path().join("asset")).unwrap(), b"fits");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn list_reports_modification_times_and_sweep_removes_only_import_temps() {
    let root = tempfile::tempdir().unwrap();
    let catalog = crate::Directory::open(root.path(), 0, 8).unwrap();
    catalog.upload("asset", b"data").unwrap();
    let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    std::fs::File::options()
        .write(true)
        .open(root.path().join("asset"))
        .unwrap()
        .set_modified(when)
        .unwrap();
    let entries = catalog.list().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].modified, when);
    let (_, abandoned) = catalog.temporary().unwrap().keep().unwrap();
    std::fs::create_dir(root.path().join(".import-directory")).unwrap();
    assert_eq!(catalog.sweep_temporaries().unwrap(), 1);
    assert!(!root.path().join(abandoned.file_name().unwrap()).exists());
    assert!(root.path().join(".import-directory").is_dir());
    assert_eq!(catalog.list().unwrap().len(), 1);
}

#[tokio::test]
async fn staging_hashes_streams_and_refuses_the_first_byte_past_the_maximum() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let catalog = crate::Directory::open(root.path(), 0, 7).unwrap();
    let chunks = |parts: &'static [&'static [u8]]| {
        crate::Upload::stream(futures_util::stream::iter(
            parts
                .iter()
                .map(|part| Ok::<_, std::io::Error>(bytes::Bytes::from_static(part))),
        ))
    };
    let staged = catalog.stage(chunks(&[b"con", b"tent"])).await.unwrap();
    assert_eq!(staged.size_bytes, 7);
    assert_eq!(staged.sha256, hex::encode(Sha256::digest(b"content")));
    catalog.publish("asset", staged.file).unwrap();
    for upload in [chunks(&[b"conte", b"nt!"]), b"content!".to_vec().into()] {
        let error = catalog.stage(upload).await.err().unwrap();
        assert_eq!(error.downcast_ref::<crate::TooLarge>().unwrap().0, 7);
    }
    let names: Vec<_> = std::fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["asset"]);
}
