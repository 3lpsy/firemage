#![cfg(test)]
#![allow(unsafe_code)]
use firemage_egress_policy::{EgressPolicy, TcpTunnel, TunnelDestination, UpstreamRoute};
use firemage_egress_proxy::{EgressManager, EgressSink, ProxyEvent, ProxyKind, Replacement};
use firemage_test_support::reserve_port;
use firemage_unix_tunnel::{Grant, authorize};
use libtest_mimic::{Arguments, Trial};
use nix::libc;
use std::{
    net::Ipv4Addr,
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpSocket, UnixListener},
};

struct Secrets;
#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for Secrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        anyhow::bail!("no secrets")
    }
}
#[derive(Default)]
struct Events(Mutex<Vec<ProxyEvent>>);
impl EgressSink for Events {
    fn emit(&self, event: ProxyEvent) {
        self.0.lock().unwrap().push(event);
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--internal-unix-connector") {
        firemage_unix_tunnel::run_inherited().unwrap();
        return;
    }
    libtest_mimic::run(
        &Arguments::from_args(),
        // Requires a home directory without shared-writable ancestors.
        vec![
            Trial::test("unix_streams_revoke_and_account_without_host_paths", || {
                tokio::runtime::Runtime::new()
                    .unwrap()
                    .block_on(run())
                    .map_err(|e| e.to_string().into())
            })
            .with_ignored_flag(true),
        ],
    )
    .exit();
}
async fn run() -> anyhow::Result<()> {
    let peer_uid = unsafe { libc::getuid() };
    let base = if peer_uid == 0 {
        std::path::PathBuf::from("/run")
    } else {
        std::env::var_os("HOME").unwrap().into()
    };
    let directory = tempfile::tempdir_in(base)?;
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755))?;
    let path = directory.path().join("host.socket");
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666))?;
    let owner = "11111111-1111-4111-8111-111111111111";
    let grant = authorize(
        &[Grant {
            name: "device".into(),
            path: path.clone(),
            owners: vec![owner.into()],
            uid: if peer_uid == 0 { 65534 } else { peer_uid },
            gid: if peer_uid == 0 {
                65534
            } else {
                unsafe { libc::getgid() }
            },
            peer_uid: Some(peer_uid),
        }],
        &Default::default(),
        owner,
        "device",
    )?;
    let events = Arc::new(Events::default());
    let manager = EgressManager::new_with_sink(directory.path().join("ca"), events.clone()).await?;
    let port = reserve_port();
    let policy = EgressPolicy {
        socks_listener: None,
        socks: Vec::new(),
        sources: Vec::new(),
        http: None,
        tunnels: vec![TcpTunnel {
            origin: None,
            connection: None,
            name: "phone".into(),
            listen_port: port,
            destination: TunnelDestination::Unix {
                grant: "device".into(),
            },
            allowed_ips: vec![],
            upstream: Some(UpstreamRoute::Direct),
        }],
    };
    let guest = Ipv4Addr::new(127, 0, 0, 2);
    assert!(
        manager
            .register(
                "vm",
                guest,
                Ipv4Addr::LOCALHOST,
                policy.clone(),
                Arc::new(Secrets)
            )
            .await
            .is_err()
    );
    manager
        .register_with_unix(
            "vm",
            guest,
            Ipv4Addr::LOCALHOST,
            policy.clone(),
            Arc::new(Secrets),
            vec![grant.clone()],
        )
        .await?;
    let socket = TcpSocket::new_v4()?;
    socket.bind((guest, 0).into())?;
    let mut client = socket.connect((Ipv4Addr::LOCALHOST, port).into()).await?;
    let (mut host, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept()).await??;
    client.write_all(&[0, 255, 1]).await?;
    let mut bytes = [0; 3];
    host.read_exact(&mut bytes).await?;
    assert_eq!(bytes, [0, 255, 1]);
    client.shutdown().await?;
    assert_eq!(
        host.read_u8().await.unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    host.write_all(&[5, 0]).await?;
    let mut bytes = [0; 2];
    client.read_exact(&mut bytes).await?;
    assert_eq!(bytes, [5, 0]);
    manager
        .replace_many(vec![Replacement {
            id: "vm".into(),
            identity: firemage_wire::NetworkIdentity::new(vec![firemage_wire::GuestGateway::new(
                guest.into(),
                Ipv4Addr::LOCALHOST.into(),
            )?])?,
            policy: None,
            secrets: Arc::new(Secrets),
            unix_grants: vec![],
        }])
        .await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), client.read_u8())
            .await?
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), host.read_u8())
            .await?
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    {
        let events = events.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert!(
            matches!(&events[0].kind,ProxyKind::UnixTunnel {name,grant} if name == "phone" && grant == "device")
        );
        assert_eq!(events[0].host.as_deref(), Some("unix:device"));
        assert_eq!((events[0].bytes_out, events[0].bytes_in), (3, 2));
        assert!(events[0].port.is_none());
    }
    anyhow::ensure!(unsafe { libc::listen(listener.as_raw_fd(), 0) } == 0);
    let _queued = std::os::unix::net::UnixStream::connect(&path)?;
    manager
        .register_with_unix(
            "vm",
            guest,
            Ipv4Addr::LOCALHOST,
            policy,
            Arc::new(Secrets),
            vec![grant],
        )
        .await?;
    let socket = TcpSocket::new_v4()?;
    socket.bind((guest, 0).into())?;
    let mut pending = socket.connect((Ipv4Addr::LOCALHOST, port).into()).await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    tokio::time::timeout(Duration::from_secs(2), manager.shutdown()).await?;
    assert!(pending.read_u8().await.is_err());
    for task in std::fs::read_dir("/proc/self/task")? {
        if let Ok(children) = std::fs::read_to_string(task?.path().join("children")) {
            assert!(children.trim().is_empty(), "connector outlived shutdown");
        }
    }
    Ok(())
}
