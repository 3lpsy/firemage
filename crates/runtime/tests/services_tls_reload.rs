use anyhow::Context;
use firemage_runtime::Runtime;
use firemage_wire::{ServiceMapCreate, ServiceMapUpdate};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::{TlsConnector, rustls};

async fn certificate(port: u16, config: Arc<rustls::ClientConfig>) -> anyhow::Result<Vec<u8>> {
    let stream = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let stream = TlsConnector::from(config)
        .connect("service.example.test".try_into()?, stream)
        .await?;
    Ok(stream.get_ref().1.peer_certificates().unwrap()[0]
        .as_ref()
        .to_vec())
}

async fn request(stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> anyhow::Result<()> {
    stream
        .write_all(b"HEAD / HTTP/1.1\r\nHost: service.example.test\r\n\r\n")
        .await?;
    let mut response = Vec::new();
    while !response.ends_with(b"\r\n\r\n") {
        anyhow::ensure!(response.len() < 8192, "oversized HTTP response headers");
        response.push(
            stream
                .read_u8()
                .await
                .context("unchanged save closed existing connection")?,
        );
    }
    anyhow::ensure!(
        response.starts_with(b"HTTP/1.1 503"),
        "unexpected HTTP response: {}",
        String::from_utf8_lossy(&response)
    );
    Ok(())
}

trait ReadWrite: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> ReadWrite for T {}

async fn run(with_tls: bool) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let db = firemage_queries::connect("sqlite::memory:").await?;
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await?
        .id;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    let uid = match unsafe { libc::geteuid() } {
        0 => 65534,
        uid => uid,
    };
    let gid = match unsafe { libc::getegid() } {
        0 => 65534,
        gid => gid,
    };
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            service_map_policy: Some(serde_json::from_value(json!({
                "enabled":true, "worker_uid":uid, "worker_gid":gid,
                "worker_limits":{"require_cgroup":false},
                "grants":[{"addresses":["127.0.0.1/32"],"ports":[{"first":port,"last":port}],"modes":["http"]}]
            }))?),
            ..Default::default()
        },
    );
    let first = rcgen::generate_simple_self_signed(vec!["service.example.test".into()])?;
    let second = rcgen::generate_simple_self_signed(vec!["service.example.test".into()])?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(first.cert.der().clone())?;
    roots.add(second.cert.der().clone())?;
    let tls = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth(),
    );
    let result = async {
        runtime.activate_services().await?;
        let vault = runtime.secrets().await?;
        vault.put(&owner, "service-cert", &first.cert.pem()).await?;
        vault.put(&owner, "service-key", &first.key_pair.serialize_pem()).await?;
        let mut input: ServiceMapCreate = serde_json::from_value(json!({"definition":{
            "alias":"reload", "enabled":true, "listener":{"mode":"http",
                "bind":{"address":"127.0.0.1","port":port},
                "tls":{"identities":[{"hostnames":["service.example.test"],
                    "certificate":{"secret":"service-cert"},"private_key":{"secret":"service-key"}}]}},
            "routes":[{"name":"web","hostnames":["service.example.test"],"guest_port":8080}]
        }}))?;
        if !with_tls
            && let firemage_wire::ServiceListener::Http { tls, .. } = &mut input.definition.listener
        {
            *tls = None;
        }
        let map = runtime.create_service_map(&owner, input).await.context(
            "starting TLS fixture worker requires bubblewrap and permitted Linux user/network/PID/cgroup namespaces; see worker stderr",
        )?;
        let stream = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).await?;
        let mut stream: Box<dyn ReadWrite> = if with_tls {
            let stream = TlsConnector::from(tls.clone())
                .connect("service.example.test".try_into()?, stream).await?;
            anyhow::ensure!(stream.get_ref().1.peer_certificates().unwrap()[0].as_ref() == first.cert.der().as_ref(),
                "initial service certificate differs from its secret");
            Box::new(stream)
        } else {
            Box::new(stream)
        };
        request(&mut stream).await?;
        let map = runtime.update_service_map(&owner, &map.id, ServiceMapUpdate {
            revision: map.revision, definition: map.definition.clone(), bindings: Some(vec![]),
        }).await?;
        request(&mut stream).await?;
        if !with_tls {
            return Ok(());
        }
        vault.put(&owner, "service-cert", &second.cert.pem()).await?;
        vault.put(&owner, "service-key", &second.key_pair.serialize_pem()).await?;
        let changed = runtime.update_service_map(&owner, &map.id, ServiceMapUpdate {
            revision: map.revision, definition: map.definition, bindings: None,
        }).await?;
        anyhow::ensure!(changed.revision == map.revision + 1, "save did not advance revision");
        anyhow::ensure!(certificate(port, tls).await? == second.cert.der().as_ref(),
            "same-definition save retained the previous service certificate");
        anyhow::Ok(())
    }.await;
    runtime.shutdown_services().await;
    result
}

fn main() {
    if std::env::args().any(|arg| arg == "--internal-svcmap-worker") {
        if let Err(error) = firemage_svcmap_worker::run_inherited() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    firemage_logging::init(firemage_logging::Profile::Command);
    libtest_mimic::run(
        &libtest_mimic::Arguments::from_args(),
        vec![
            libtest_mimic::Trial::test("same_definition_save_reloads_frontend_certificate", || {
                tokio::runtime::Runtime::new()
                    .unwrap()
                    .block_on(async {
                        tokio::time::timeout(Duration::from_secs(45), run(true))
                            .await
                            .context("TLS reload fixture exceeded 45 seconds")?
                    })
                    .map_err(|error: anyhow::Error| format!("{error:#}").into())
            })
            .with_ignored_flag(true),
            libtest_mimic::Trial::test("same_definition_save_preserves_plain_connection", || {
                tokio::runtime::Runtime::new()
                    .unwrap()
                    .block_on(async {
                        tokio::time::timeout(Duration::from_secs(45), run(false))
                            .await
                            .context("plain service fixture exceeded 45 seconds")?
                    })
                    .map_err(|error: anyhow::Error| format!("{error:#}").into())
            })
            .with_ignored_flag(true),
        ],
    )
    .exit();
}
