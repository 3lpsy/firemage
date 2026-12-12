use super::*;
use firemage_test_support::reserve_port;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket},
};

const VM: &str = "aabbccdd-1111-2222-3333-444455556666";
fn identity() -> firemage_wire::NetworkIdentity {
    firemage_wire::NetworkIdentity::new(vec![
        firemage_wire::GuestGateway::new(
            "127.0.0.2".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap(),
    ])
    .unwrap()
}
fn policy(port: u16) -> EgressPolicy {
    EgressPolicy {
        socks_listener: None,
        socks: Vec::new(),
        sources: Vec::new(),
        http: Some(firemage_egress_policy::HttpProxy {
            port,
            upstream_ca_pem: None,
            rules: Vec::new(),
        }),
        tunnels: Vec::new(),
    }
}
struct Echo;
impl BrokerHandler for Echo {
    fn serve(
        &self,
        mut connection: BrokerConnection,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            assert_eq!(connection.vm, VM);
            assert_eq!(connection.generation, 7);
            let _ = connection.stream.write_all(b"ready").await;
            let mut byte = [0];
            loop {
                let read = tokio::select! {
                    _ = connection.cancel.cancelled() => break,
                    read = connection.stream.read(&mut byte) => read,
                };
                if !matches!(read, Ok(1)) {
                    break;
                }
                if connection.stream.write_all(&byte).await.is_err() {
                    break;
                }
            }
            let _ = connection.stream.shutdown().await;
        })
    }
}

#[tokio::test]
async fn failed_second_family_bind_never_publishes_first_family() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let port = reserve_port();
    let mut pairs = identity().pairs().to_vec();
    pairs.push(
        firemage_wire::GuestGateway::new(
            "fdff:ffff:ffff:ffff::2".parse().unwrap(),
            "fdff:ffff:ffff:ffff::1".parse().unwrap(),
        )
        .unwrap(),
    );
    let dual = firemage_wire::NetworkIdentity::new(pairs).unwrap();
    assert!(manager.preflight_brokers(VM, &dual, &[port]).await.is_err());
    assert!(!manager.is_registered(VM).await);
    assert!(manager.inner.shared.state.read().await.listeners.is_empty());
    assert!(
        manager
            .register_network(
                VM,
                dual,
                policy(port),
                Arc::new(firemage_outbound::NoSecrets),
                Vec::new()
            )
            .await
            .is_err()
    );
    assert!(!manager.is_registered(VM).await);
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    manager.shutdown().await;
}

#[tokio::test]
async fn broker_routes_survive_policy_edits_and_revoke_after_draining() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let broker_port = reserve_port();
    let conflict = TcpListener::bind((Ipv4Addr::LOCALHOST, broker_port))
        .await
        .unwrap();
    assert!(
        manager
            .preflight_brokers(VM, &identity(), &[broker_port])
            .await
            .is_err()
    );
    assert!(!manager.is_registered(VM).await);
    drop(conflict);
    manager
        .preflight_brokers(VM, &identity(), &[broker_port])
        .await
        .unwrap();
    assert!(manager.inner.shared.state.read().await.listeners.is_empty());
    manager
        .replace_brokers(
            VM,
            identity(),
            vec![BrokerRoute::new(broker_port, 7, None, Arc::new(Echo)).unwrap()],
        )
        .await
        .unwrap();
    assert!(!manager.is_egress_registered(VM).await);
    manager
        .preflight_brokers(VM, &identity(), &[broker_port])
        .await
        .unwrap();
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut stream = socket
        .connect((Ipv4Addr::LOCALHOST, broker_port).into())
        .await
        .unwrap();
    let mut ready = [0; 5];
    stream.read_exact(&mut ready).await.unwrap();
    assert_eq!(&ready, b"ready");
    let budget = manager.inner.shared.state.read().await.registrations[VM]
        .connections
        .clone();
    let replacement = |policy| Replacement {
        id: VM.into(),
        identity: identity(),
        policy: Some(policy),
        secrets: Arc::new(firemage_outbound::NoSecrets),
        unix_grants: Vec::new(),
    };
    assert!(
        manager
            .replace_many(vec![replacement(policy(broker_port))])
            .await
            .is_err()
    );
    assert!(!manager.is_egress_registered(VM).await);
    let next_port = reserve_port();
    manager
        .replace_many(vec![replacement(policy(next_port))])
        .await
        .unwrap();
    assert!(manager.is_egress_registered(VM).await);
    assert!(
        manager
            .preflight_brokers(VM, &identity(), &[next_port])
            .await
            .is_err()
    );
    assert!(Arc::ptr_eq(
        &budget,
        &manager.inner.shared.state.read().await.registrations[VM].connections
    ));
    stream.write_all(b"p").await.unwrap();
    assert_eq!(stream.read_u8().await.unwrap(), b'p');

    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut stream = socket
        .connect((Ipv4Addr::LOCALHOST, broker_port).into())
        .await
        .unwrap();
    stream.read_exact(&mut ready).await.unwrap();
    manager.fence_brokers(VM).await.unwrap();
    assert_eq!(stream.read(&mut ready).await.unwrap(), 0);
    assert!(
        TcpListener::bind((Ipv4Addr::LOCALHOST, broker_port))
            .await
            .is_err()
    );
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut refused = socket
        .connect((Ipv4Addr::LOCALHOST, broker_port).into())
        .await
        .unwrap();
    assert_eq!(refused.read(&mut ready).await.unwrap(), 0);
    manager
        .replace_brokers(VM, identity(), Vec::new())
        .await
        .unwrap();
    assert_eq!(stream.read(&mut ready).await.unwrap(), 0);
    assert!(manager.is_egress_registered(VM).await);
    assert!(
        TcpListener::bind((Ipv4Addr::LOCALHOST, broker_port))
            .await
            .is_ok()
    );
    manager.shutdown().await;
}

async fn connect_broker(port: u16, active: bool) -> tokio::net::TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut stream = socket
        .connect((Ipv4Addr::LOCALHOST, port).into())
        .await
        .unwrap();
    let mut ready = [0; 5];
    if active {
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            stream.read_exact(&mut ready),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(&ready, b"ready");
    } else {
        let count =
            tokio::time::timeout(std::time::Duration::from_secs(2), stream.read(&mut ready))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(count, 0);
    }
    stream
}

#[tokio::test]
async fn paused_credentials_keep_reserved_ports_across_hardware_replacement_and_resume() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let credentials_port = reserve_port();
    let credentials = BrokerRoute::new(credentials_port, 7, None, Arc::new(Echo))
        .unwrap()
        .with_group(BrokerGroup::Credentials);
    manager
        .replace_broker_group(
            VM,
            identity(),
            BrokerGroup::Credentials,
            vec![credentials.clone()],
        )
        .await
        .unwrap();
    let hardware_port = reserve_port();
    manager
        .replace_broker_group(
            VM,
            identity(),
            BrokerGroup::Hardware,
            vec![BrokerRoute::new(hardware_port, 7, None, Arc::new(Echo)).unwrap()],
        )
        .await
        .unwrap();
    let mut held = connect_broker(credentials_port, true).await;
    manager
        .fence_broker_group(VM, Some(BrokerGroup::Credentials))
        .await
        .unwrap();
    assert_eq!(
        held.read_u8().await.unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    connect_broker(credentials_port, false).await;
    assert!(
        TcpListener::bind((Ipv4Addr::LOCALHOST, credentials_port))
            .await
            .is_err()
    );

    // A retained canceled route cannot be repurposed as a new group or endpoint.
    assert!(
        manager
            .replace_broker_group(
                VM,
                identity(),
                BrokerGroup::Hardware,
                vec![credentials.clone().with_group(BrokerGroup::Hardware)]
            )
            .await
            .is_err()
    );
    let moved_port = reserve_port();
    let mut moved = credentials.clone();
    moved.port = moved_port;
    assert!(
        manager
            .replace_broker_group(VM, identity(), BrokerGroup::Credentials, vec![moved])
            .await
            .is_err()
    );
    let revoked_port = reserve_port();
    let revoked = BrokerRoute::new(revoked_port, 7, None, Arc::new(Echo)).unwrap();
    revoked.cancel.cancel();
    assert!(
        manager
            .replace_broker_group(VM, identity(), BrokerGroup::Hardware, vec![revoked])
            .await
            .is_err()
    );

    manager
        .fence_broker_group(VM, Some(BrokerGroup::Hardware))
        .await
        .unwrap();
    manager
        .remove_broker_group(VM, BrokerGroup::Hardware)
        .await
        .unwrap();
    connect_broker(credentials_port, false).await;
    assert!(
        TcpListener::bind((Ipv4Addr::LOCALHOST, credentials_port))
            .await
            .is_err()
    );
    manager
        .replace_broker_group(
            VM,
            identity(),
            BrokerGroup::Hardware,
            vec![BrokerRoute::new(hardware_port, 7, None, Arc::new(Echo)).unwrap()],
        )
        .await
        .unwrap();
    let mut hardware = connect_broker(hardware_port, true).await;
    manager
        .replace_broker_group(
            VM,
            identity(),
            BrokerGroup::Credentials,
            vec![
                BrokerRoute::new(credentials_port, 7, None, Arc::new(Echo))
                    .unwrap()
                    .with_group(BrokerGroup::Credentials),
            ],
        )
        .await
        .unwrap();
    let mut resumed = connect_broker(credentials_port, true).await;
    resumed.write_all(b"c").await.unwrap();
    assert_eq!(resumed.read_u8().await.unwrap(), b'c');
    hardware.write_all(b"h").await.unwrap();
    assert_eq!(hardware.read_u8().await.unwrap(), b'h');
    manager.unregister(VM).await;
    assert!(
        TcpListener::bind((Ipv4Addr::LOCALHOST, credentials_port))
            .await
            .is_ok()
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn registration_changes_reach_the_vms_log() {
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    manager
        .register_network(
            VM,
            identity(),
            policy(reserve_port()),
            Arc::new(firemage_outbound::NoSecrets),
            Vec::new(),
        )
        .await
        .unwrap();
    manager.unregister(VM).await;
    let egress = firemage_vm_log_layer::VmLogSource::Egress;
    assert_eq!(
        recorded.for_vm(VM),
        vec![
            (egress, "egress registered".into()),
            (egress, "egress unregistered".into())
        ]
    );
}
