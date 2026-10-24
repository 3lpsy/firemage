use super::CaptureReason;
use super::capture::{Capture, Live};
use crate::Runtime;
use firemage_network::MonitorRules;
use firemage_wire::{MonitoringLevel, NetworkEventFilter, NetworkEventKind, VmSpec};
use serde_json::json;
use std::sync::{Arc, Mutex, atomic::AtomicU64};
use tokio_util::sync::CancellationToken;

#[path = "tests/clear_tests.rs"]
mod clear_tests;
#[path = "tests/page_tests.rs"]
mod page_tests;

fn runtime(dir: &std::path::Path, db: firemage_queries::DatabaseConnection, rows: u64) -> Runtime {
    Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.into()),
            allow_trusted_vms: Some(true),
            network_max_rows: Some(rows),
            ..Default::default()
        },
    )
}
async fn owner(db: &firemage_queries::DatabaseConnection) -> String {
    let owner = firemage_queries::add_user(db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    firemage_queries::insert_network(
        db,
        &owner,
        "net",
        json!({"name":"net","subnet":"172.30.0.0/24","gateway":"172.30.0.1","policy":{"mode":"isolated"}}).to_string(),
    )
    .await
    .unwrap();
    owner
}
fn spec(kind: &str) -> VmSpec {
    serde_json::from_value(json!({
        "name":"mon","kind":kind,"security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/runner:stable"},
        "network":{"network":"net","address":"172.30.0.2","mac":"02:00:00:00:00:02"},
        "monitoring":{"network":true,"level":"metadata"}
    }))
    .unwrap()
}
/// A capture without kernel sockets: the writer, markers and cascades are what is under test.
async fn detached(
    runtime: &Runtime,
    owner: &str,
    vm: &str,
    run: Option<&str>,
) -> (
    Arc<Capture>,
    tokio::sync::mpsc::Sender<firemage_wire::NetworkEvent>,
) {
    detached_for(runtime, owner, vm, run, CaptureReason::Boot, false).await
}

async fn detached_for(
    runtime: &Runtime,
    owner: &str,
    vm: &str,
    run: Option<&str>,
    reason: CaptureReason,
    nflog_unavailable: bool,
) -> (
    Arc<Capture>,
    tokio::sync::mpsc::Sender<firemage_wire::NetworkEvent>,
) {
    let _history = runtime.lock_network_history().await;
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let rows = firemage_queries::count_events_in_scope(&runtime.db, owner, vm, run)
        .await
        .unwrap();
    let capture = Arc::new(Capture {
        websockets: Mutex::new(Default::default()),
        vm_id: vm.into(),
        owner: owner.into(),
        run: run.map(str::to_owned),
        guest: "172.30.0.2".parse().unwrap(),
        level: MonitoringLevel::Metadata,
        rules: MonitorRules {
            group: Some(4096),
            rate: 2000,
        },
        session: None,
        tx: tx.clone(),
        sink_dropped: AtomicU64::new(0),
        live: Arc::new(Mutex::new(Live {
            rows,
            capped: rows >= runtime.config.network_max_rows(),
            nflog_unavailable,
            ..Default::default()
        })),
        admission_closed: CancellationToken::new(),
        counter_read: tokio::sync::Mutex::new(()),
        checkpoint: tokio::sync::Mutex::new(()),
        stop_reason: Mutex::new(Default::default()),
        stop: CancellationToken::new(),
        writer: Mutex::new(None),
    });
    runtime
        .register_capture(capture.clone(), rx, reason)
        .await
        .unwrap();
    (capture, tx)
}
fn flow(at: i64) -> firemage_wire::NetworkEvent {
    let mut event = super::writer::marker(json!({"packets": 2}));
    event.kind = NetworkEventKind::Flow;
    event.verdict = firemage_wire::Verdict::Allowed;
    event.at = at;
    event.host = Some("api.example.com".into());
    event.bytes_in = 10;
    event
}
fn kinds(events: &firemage_wire::NetworkEventList) -> Vec<String> {
    events
        .events
        .iter()
        .map(|e| {
            e.detail
                .as_ref()
                .and_then(|d| d["kind"].as_str())
                .unwrap_or(e.kind.as_str())
                .to_owned()
        })
        .collect()
}

#[tokio::test]
async fn recovered_capture_preserves_boot_count_diagnostics_and_flow_writes() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 1000);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (_, tx) = detached(&runtime, &owner, &vm.id, None).await;
    tx.send(flow(1000)).await.unwrap();
    runtime.stop_capture(&vm.id).await;

    let (_, tx) = detached_for(
        &runtime,
        &owner,
        &vm.id,
        None,
        CaptureReason::Recovery,
        true,
    )
    .await;
    tx.send(flow(2000)).await.unwrap();
    runtime.stop_capture(&vm.id).await;
    let events = runtime
        .network_events(&owner, &vm.id, &NetworkEventFilter::default())
        .await
        .unwrap();
    let labels = kinds(&events);
    assert_eq!(labels.iter().filter(|kind| *kind == "boot").count(), 1);
    assert_eq!(
        labels
            .iter()
            .filter(|kind| *kind == "nflog-unavailable")
            .count(),
        1
    );
    assert_eq!(labels.iter().filter(|kind| *kind == "flow").count(), 2);

    detached(&runtime, &owner, &vm.id, None).await;
    runtime.stop_capture(&vm.id).await;
    let events = runtime
        .network_events(&owner, &vm.id, &NetworkEventFilter::default())
        .await
        .unwrap();
    assert_eq!(
        kinds(&events).iter().filter(|kind| *kind == "boot").count(),
        2
    );
}

#[tokio::test]
async fn persistent_capture_writes_boot_and_stop_markers_batches_and_caps_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 5);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (capture, tx) = detached(&runtime, &owner, &vm.id, None).await;
    for i in 0..3 {
        tx.send(flow(1000 + i)).await.unwrap();
    }
    // A full channel counts as a drop through the proxy sink path.
    for _ in 0..12 {
        capture.offer(flow(2000));
    }
    runtime.stop_capture(&vm.id).await;
    let events = runtime
        .network_events(&owner, &vm.id, &NetworkEventFilter::default())
        .await
        .unwrap();
    let labels = kinds(&events);
    assert_eq!(labels[labels.len() - 1], "boot");
    assert!(labels.contains(&"row-cap".to_owned()), "{labels:?}");
    assert!(labels.contains(&"dropped".to_owned()), "{labels:?}");
    assert!(
        !labels.contains(&"stop".to_owned()),
        "stop marker is not written past the cap"
    );
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert_eq!(summary.rows, 5 + 1, "cap plus the cap marker itself");
    assert!(summary.enabled && !summary.active);
    assert_eq!(summary.level, Some(MonitoringLevel::Metadata));
    assert_eq!(summary.row_cap, 5);
    // The cap holds across boots until the history is cleared (stopped Persistent VM only).
    assert!(runtime.clear_network(&owner, &vm.id, None).await.is_ok());
    let (_, tx) = detached(&runtime, &owner, &vm.id, None).await;
    tx.send(flow(3000)).await.unwrap();
    runtime.stop_capture(&vm.id).await;
    runtime.stop_capture(&vm.id).await;
    let events = runtime
        .network_events(&owner, &vm.id, &NetworkEventFilter::default())
        .await
        .unwrap();
    assert_eq!(kinds(&events), ["stop", "flow", "boot"]);
    assert_eq!(
        runtime
            .clear_network(&owner, &vm.id, None)
            .await
            .unwrap()
            .deleted,
        3
    );
}

#[tokio::test]
async fn job_runs_scope_rows_finalize_totals_refuse_live_clear_and_cascade() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 1000);
    let vm = runtime.define(&owner, spec("job")).await.unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let run = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    std::fs::create_dir_all(runtime.run_directory(&vm.id, &run.id)).unwrap();
    std::fs::write(runtime.pcap_path(&vm.id, Some(&run.id)), vec![0u8; 64]).unwrap();
    let (capture, tx) = detached(&runtime, &owner, &vm.id, Some(&run.id)).await;
    tx.send(flow(1)).await.unwrap();
    tx.send(flow(2)).await.unwrap();
    let error = runtime
        .clear_network(&owner, &vm.id, None)
        .await
        .unwrap_err();
    assert!(error.is::<crate::CaptureActive>());
    let error = runtime
        .clear_network(&owner, &vm.id, Some(&run.id))
        .await
        .unwrap_err();
    assert!(error.is::<crate::CaptureActive>());
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert!(summary.active, "the latest run is the live capture");
    assert_eq!(summary.pcap_bytes, 64);
    runtime.stop_capture(&vm.id).await;
    assert!(runtime.capture(&vm.id).is_none() && capture.writer.lock().unwrap().is_none());
    let finished = runtime
        .finalize_run(&row, run.clone(), firemage_wire::RunState::Stopped, None)
        .await
        .unwrap();
    assert_eq!((finished.network_rows, finished.network_bytes), (2, 64));
    let run_view = firemage_queries::run_view(finished);
    assert_eq!(run_view.network_rows, 2);
    let events = runtime
        .network_events(&owner, &vm.id, &NetworkEventFilter::default())
        .await
        .unwrap();
    assert_eq!(
        events.total, 2,
        "a Job read without a run reads the latest run"
    );
    assert_eq!(events.events[0].run.as_deref(), Some(run.id.as_str()));
    assert!(
        runtime
            .network_events(
                "0e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b",
                &vm.id,
                &NetworkEventFilter::default()
            )
            .await
            .is_err(),
        "foreign owner cannot read"
    );
    let cleared = runtime
        .clear_network(&owner, &vm.id, Some(&run.id))
        .await
        .unwrap();
    assert_eq!((cleared.deleted, cleared.pcap_removed), (2, true));
    assert!(!runtime.pcap_path(&vm.id, Some(&run.id)).exists());
    // VM delete cascades the remaining rows of every run.
    let (_, tx) = detached(&runtime, &owner, &vm.id, Some(&run.id)).await;
    tx.send(flow(3)).await.unwrap();
    runtime.stop_capture(&vm.id).await;
    runtime
        .delete_runs(&owner, &vm.id, std::slice::from_ref(&run.id))
        .await
        .unwrap();
    assert_eq!(
        firemage_queries::count_events_in_scope(&runtime.db, &owner, &vm.id, None)
            .await
            .unwrap(),
        0
    );
}

#[test]
fn counter_deltas_survive_table_replacement() {
    use firemage_network::Counter;
    let mut live = Live::default();
    let reading = |p: u64| {
        [(
            "denied".to_owned(),
            Counter {
                packets: p,
                bytes: p * 10,
            },
        )]
        .into()
    };
    super::writer::fold_counters(&mut live, reading(5));
    super::writer::fold_counters(&mut live, reading(8));
    assert_eq!(live.counters["denied"].packets, 8);
    // The network layer banks eight old packets before two arrive in the replacement table.
    super::writer::fold_counters(&mut live, reading(10));
    assert_eq!(live.counters["denied"].packets, 10);
    super::writer::fold_counters(&mut live, reading(1));
    assert_eq!(
        live.counters["denied"].packets, 11,
        "a lower reading is a reset too"
    );
}

#[test]
fn proxy_events_map_to_http_and_tunnel_rows() {
    use firemage_egress_proxy::{ProxyEvent, ProxyKind};
    let guest = "172.30.0.2".parse().unwrap();
    let mut http = ProxyEvent::new("vm", ProxyKind::Http, firemage_wire::Verdict::Denied);
    http.path = Some("/x?token".into());
    http.headers = Some([("authorization".to_owned(), "<redacted>".to_owned())].into());
    let row = super::sink::convert(http, guest);
    assert_eq!(row.kind, NetworkEventKind::Http);
    assert_eq!(row.src, Some(guest));
    assert_eq!(row.headers.unwrap()["authorization"], "<redacted>");
    let tunnel = ProxyEvent::new(
        "vm",
        ProxyKind::Tunnel {
            name: "echo".into(),
            target: ("db".into(), 5432),
        },
        firemage_wire::Verdict::Allowed,
    );
    let row = super::sink::convert(tunnel, guest);
    assert_eq!(row.kind, NetworkEventKind::Tunnel);
    assert_eq!(row.detail.unwrap()["target"], "db:5432");
    let socks = ProxyEvent::new(
        "vm",
        ProxyKind::Socks {
            transport: firemage_wire::SocksTransport::Udp,
        },
        firemage_wire::Verdict::Denied,
    );
    let row = super::sink::convert(socks, guest);
    assert_eq!(row.proto.as_deref(), Some("udp"));
    assert_eq!(row.detail.unwrap()["transport"], "udp");
}

fn websocket_proxy(
    vm: &str,
    session_id: &str,
    revision: u64,
    closed: bool,
) -> firemage_egress_proxy::ProxyEvent {
    use firemage_wire::{WebSocketSession, WebSocketState, WebSocketTermination};
    let mut event = firemage_egress_proxy::ProxyEvent::new(
        vm,
        firemage_egress_proxy::ProxyKind::Http,
        firemage_wire::Verdict::Allowed,
    );
    event.at_ms = 1000;
    event.status = Some(101);
    event.bytes_in = revision * 10;
    event.bytes_out = revision * 20;
    event.duration_ms = revision * 100;
    event.detail = Some(
        json!({"protocol":"websocket", "websocket": WebSocketSession {
            session_id: session_id.into(), revision, started_at_ms: 1000, updated_at_ms: 1000 + revision as i64 * 100,
            state: if closed { WebSocketState::Closed } else { WebSocketState::Open },
            termination: closed.then_some(WebSocketTermination::PeerEof),
        }}),
    );
    event
}

async fn manual_capture(
    runtime: &Runtime,
    owner: &str,
    vm: &str,
    run: Option<&str>,
) -> (
    Arc<Capture>,
    tokio::sync::mpsc::Sender<firemage_wire::NetworkEvent>,
    tokio::sync::mpsc::Receiver<firemage_wire::NetworkEvent>,
) {
    let _history = runtime.lock_network_history().await;
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let capture = Arc::new(Capture {
        websockets: Mutex::new(Default::default()),
        vm_id: vm.into(),
        owner: owner.into(),
        run: run.map(str::to_owned),
        guest: "172.30.0.2".parse().unwrap(),
        level: MonitoringLevel::Metadata,
        rules: MonitorRules {
            group: None,
            rate: 2000,
        },
        session: None,
        tx: tx.clone(),
        sink_dropped: AtomicU64::new(0),
        live: Arc::new(Mutex::new(Live::default())),
        admission_closed: CancellationToken::new(),
        counter_read: tokio::sync::Mutex::new(()),
        checkpoint: tokio::sync::Mutex::new(()),
        stop_reason: Mutex::new(Default::default()),
        stop: CancellationToken::new(),
        writer: Mutex::new(None),
    });
    if run.is_none() {
        runtime
            .write_batch(
                &capture,
                vec![super::writer::marker(json!({"kind":"boot"}))],
            )
            .await;
    }
    runtime
        .captures
        .lock()
        .unwrap()
        .insert(vm.into(), capture.clone());
    (capture, tx, rx)
}

#[tokio::test]
async fn websocket_session_finishes_under_row_cap_and_full_packet_queue_without_duplicate_totals() {
    use firemage_egress_proxy::EgressSink;
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 2);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (capture, tx, _rx) = manual_capture(&runtime, &owner, &vm.id, None).await;
    let sink = super::RuntimeSink {
        captures: runtime.captures.clone(),
    };
    let id = uuid::Uuid::new_v4().to_string();
    let handle = sink.websocket(websocket_proxy(&vm.id, &id, 1, false));
    runtime.flush_websockets(&capture).await;
    capture.live.lock().unwrap().capped = true;
    for _ in 0..8 {
        tx.try_send(flow(2000)).unwrap();
    }
    assert!(matches!(
        tx.try_send(flow(2000)),
        Err(tokio::sync::mpsc::error::TrySendError::Full(_))
    ));
    handle.update(websocket_proxy(&vm.id, &id, 2, false));
    handle.update(websocket_proxy(&vm.id, &id, 3, true));
    handle.update(websocket_proxy(&vm.id, &id, 2, false));
    runtime.flush_websockets(&capture).await;
    let filter = NetworkEventFilter {
        protocol: Some(firemage_wire::NetworkProtocol::WebSocket),
        ..Default::default()
    };
    let rows = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();
    assert_eq!(rows.total, 1);
    assert_eq!(rows.events[0].bytes_in, 30);
    assert_eq!(rows.events[0].bytes_out, 60);
    assert_eq!(
        rows.events[0].detail.as_ref().unwrap()["websocket"]["state"],
        "closed"
    );
    assert_eq!(capture.live().rows, 2);
    assert!(capture.websockets.lock().unwrap().is_empty());
    let summary = firemage_queries::network_summary(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    assert_eq!(summary.allowed_bytes, 90);
    runtime.stop_capture(&vm.id).await;
}

#[tokio::test]
async fn websocket_handle_remains_bound_to_original_run_and_monitoring_off_retains_nothing() {
    use firemage_egress_proxy::EgressSink;
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 100);
    let vm = runtime.define(&owner, spec("job")).await.unwrap();
    let sink = super::RuntimeSink {
        captures: runtime.captures.clone(),
    };
    let id = uuid::Uuid::new_v4().to_string();
    let off = sink.websocket(websocket_proxy(&vm.id, &id, 1, false));
    off.update(websocket_proxy(&vm.id, &id, 2, true));
    let first = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    let (old, _, _old_rx) = manual_capture(&runtime, &owner, &vm.id, Some(&first.id)).await;
    let handle = sink.websocket(websocket_proxy(&vm.id, &id, 1, false));
    runtime.flush_websockets(&old).await;
    let second = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    let (new, _, _new_rx) = manual_capture(&runtime, &owner, &vm.id, Some(&second.id)).await;
    handle.update(websocket_proxy(&vm.id, &id, 2, true));
    runtime.flush_websockets(&old).await;
    runtime.flush_websockets(&new).await;
    let old_rows = firemage_queries::network_events(
        &runtime.db,
        &owner,
        &vm.id,
        &NetworkEventFilter {
            run: Some(first.id),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let new_rows = firemage_queries::network_events(
        &runtime.db,
        &owner,
        &vm.id,
        &NetworkEventFilter {
            run: Some(second.id),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(old_rows.total, 1);
    assert_eq!(old_rows.events[0].bytes_in, 20);
    assert_eq!(new_rows.total, 0);
    runtime.stop_capture(&vm.id).await;
}

#[tokio::test]
async fn websocket_retained_state_is_bounded_and_stop_finalizes_open_rows() {
    use firemage_egress_proxy::EgressSink;
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 1000);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (capture, _) = detached(&runtime, &owner, &vm.id, None).await;
    let sink = super::RuntimeSink {
        captures: runtime.captures.clone(),
    };
    for _ in 0..130 {
        sink.websocket(websocket_proxy(
            &vm.id,
            &uuid::Uuid::new_v4().to_string(),
            1,
            false,
        ));
    }
    assert_eq!(capture.websockets.lock().unwrap().len(), 128);
    assert!(
        capture
            .sink_dropped
            .load(std::sync::atomic::Ordering::Relaxed)
            >= 2
    );
    runtime.stop_capture(&vm.id).await;
    let filter = NetworkEventFilter {
        protocol: Some(firemage_wire::NetworkProtocol::WebSocket),
        ..Default::default()
    };
    let rows = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();
    assert_eq!(rows.total, 128);
    for row in rows.events {
        assert_eq!(
            row.detail.as_ref().unwrap()["websocket"]["state"],
            "observation_ended"
        );
        assert_eq!(
            row.detail.as_ref().unwrap()["websocket"]["termination"],
            "capture_stopped"
        );
    }
    assert!(capture.websockets.lock().unwrap().is_empty());
}

#[tokio::test]
async fn websocket_real_proxy_session_persists_open_and_closed_with_relay_totals() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 100);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (capture, _, _rx) = manual_capture(&runtime, &owner, &vm.id, None).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = listener.local_addr().unwrap();
    let origin_task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(stream.read_u8().await.unwrap());
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n").await.unwrap();
        let mut frame = [0; 7];
        stream.read_exact(&mut frame).await.unwrap();
        assert_eq!(&frame, b"\x82\x81\0\0\0\0x");
        stream.write_all(b"\x82\x01x").await.unwrap();
        let _ = stream.read_u8().await;
    });
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let manager = firemage_egress_proxy::EgressManager::new_with_sink(
        dir.path(),
        Arc::new(super::RuntimeSink {
            captures: runtime.captures.clone(),
        }),
    )
    .await
    .unwrap();
    let policy = serde_json::from_value(json!({"http":{"port":port,"rules":[{
        "host":"127.0.0.1","port":origin.port(),"methods":["GET"],
        "allowed_ips":["127.0.0.0/8"],"upstream":{"mode":"direct"},"websocket":{}
    }]}}))
    .unwrap();
    manager
        .register(
            &vm.id,
            "127.0.0.2".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            policy,
            Arc::new(firemage_outbound::NoSecrets),
        )
        .await
        .unwrap();
    let client = tokio::net::TcpSocket::new_v4().unwrap();
    client.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut client = client.connect(([127, 0, 0, 1], port).into()).await.unwrap();
    let request = format!(
        "GET ws://{origin}/events HTTP/1.1\r\nHost: {origin}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    client.write_all(request.as_bytes()).await.unwrap();
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        headers.push(client.read_u8().await.unwrap());
    }
    assert!(headers.starts_with(b"HTTP/1.1 101"));
    client.write_all(b"\x82\x81\0\0\0\0x").await.unwrap();
    let mut echo = [0; 3];
    client.read_exact(&mut echo).await.unwrap();
    assert_eq!(&echo, b"\x82\x01x");
    runtime.flush_websockets(&capture).await;
    let filter = NetworkEventFilter {
        protocol: Some(firemage_wire::NetworkProtocol::WebSocket),
        ..Default::default()
    };
    let rows = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();
    assert_eq!(rows.total, 1);
    assert_eq!(
        rows.events[0].detail.as_ref().unwrap()["websocket"]["state"],
        "open"
    );
    let id = rows.events[0].id;
    manager.unregister(&vm.id).await;
    runtime.flush_websockets(&capture).await;
    let rows = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();
    assert_eq!(rows.total, 1);
    assert_eq!(rows.events[0].id, id);
    assert_eq!((rows.events[0].bytes_in, rows.events[0].bytes_out), (3, 7));
    assert_eq!(
        rows.events[0].detail.as_ref().unwrap()["websocket"]["state"],
        "closed"
    );
    origin_task.await.unwrap();
    runtime.stop_capture(&vm.id).await;
}

#[tokio::test]
async fn completed_job_summary_uses_selected_run_monitoring_override() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 1000);
    for default_enabled in [false, true] {
        let mut definition = spec("job");
        definition.name = format!("monitor-{default_enabled}");
        definition.monitoring.network = default_enabled;
        // Separate VM addresses keep catalog uniqueness checks meaningful.
        definition.network.as_mut().unwrap().address = Some(if default_enabled {
            "172.30.0.3".parse().unwrap()
        } else {
            "172.30.0.2".parse().unwrap()
        });
        definition.network.as_mut().unwrap().mac = Some(if default_enabled {
            "02:00:00:00:00:03".into()
        } else {
            "02:00:00:00:00:02".into()
        });
        let vm = runtime.define(&owner, definition).await.unwrap();
        let mut recorded = Vec::new();
        for setting in [
            Some(firemage_wire::MonitoringSpec {
                network: true,
                level: MonitoringLevel::Metadata,
            }),
            Some(firemage_wire::MonitoringSpec {
                network: true,
                level: MonitoringLevel::Pcap,
            }),
            Some(firemage_wire::MonitoringSpec::default()),
            None,
        ] {
            let overrides = firemage_wire::RunOverrides {
                monitoring: setting.clone(),
                ..Default::default()
            };
            let run = firemage_queries::insert_run(
                &runtime.db,
                &owner,
                &vm.id,
                Some(serde_json::to_string(&overrides).unwrap()),
            )
            .await
            .unwrap();
            let run = firemage_queries::set_run_state(
                &runtime.db,
                run,
                firemage_wire::RunState::Stopped,
                None,
                Some(0),
                Some(1),
                None,
            )
            .await
            .unwrap();
            let enabled = setting.as_ref().map_or(default_enabled, |s| s.network);
            let level = enabled.then_some(
                setting
                    .as_ref()
                    .map_or(MonitoringLevel::Metadata, |s| s.level),
            );
            let latest = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
            assert_eq!(
                (latest.enabled, latest.level, latest.active),
                (enabled, level, false)
            );
            recorded.push((run.id, enabled, level));
        }
        let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
            .await
            .unwrap();
        let mut changed: VmSpec = serde_json::from_str(&row.spec).unwrap();
        changed.monitoring.network = !default_enabled;
        firemage_queries::update_vm_spec_live(
            &runtime.db,
            row,
            changed.name.clone(),
            serde_json::to_string(&changed).unwrap(),
        )
        .await
        .unwrap();
        for (run, enabled, level) in recorded {
            let historical = runtime
                .network_summary(&owner, &vm.id, Some(&run))
                .await
                .unwrap();
            assert_eq!(
                (historical.enabled, historical.level, historical.active),
                (enabled, level, false)
            );
        }
    }
}

#[tokio::test]
async fn monitoring_toggle_ends_observation_without_rebinding_existing_websocket() {
    use super::reasons::CaptureStopReason;
    use firemage_egress_proxy::EgressSink;
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 100);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (old, _) = detached_for(
        &runtime,
        &owner,
        &vm.id,
        None,
        CaptureReason::MonitoringEnabled,
        false,
    )
    .await;
    let sink = super::RuntimeSink {
        captures: runtime.captures.clone(),
    };
    let id = uuid::Uuid::new_v4().to_string();
    let handle = sink.websocket(websocket_proxy(&vm.id, &id, 1, false));
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if old
                .websockets
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|snapshot| snapshot.persisted)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime
        .stop_capture_for(&vm.id, CaptureStopReason::MonitoringDisabled)
        .await
        .unwrap();
    let (_new, _) = detached_for(
        &runtime,
        &owner,
        &vm.id,
        None,
        CaptureReason::MonitoringEnabled,
        false,
    )
    .await;
    handle.update(websocket_proxy(&vm.id, &id, 2, true));
    let rows = runtime
        .network_events(&owner, &vm.id, &NetworkEventFilter::default())
        .await
        .unwrap();
    let websocket = rows
        .events
        .iter()
        .find(|event| {
            event
                .detail
                .as_ref()
                .is_some_and(|detail| detail["protocol"] == "websocket")
        })
        .unwrap();
    assert_eq!(
        websocket.detail.as_ref().unwrap()["websocket"]["state"],
        "observation_ended"
    );
    assert_eq!(
        websocket.detail.as_ref().unwrap()["websocket"]["termination"],
        "monitoring_disabled"
    );
    assert_eq!(
        websocket.detail.as_ref().unwrap()["websocket"]["revision"],
        2
    );
    assert!(rows.events.iter().all(|event| {
        event
            .detail
            .as_ref()
            .is_none_or(|detail| detail["kind"] != "boot" && detail["kind"] != "stop")
    }));
    assert_eq!(
        rows.events
            .iter()
            .filter(|event| event
                .detail
                .as_ref()
                .is_some_and(|detail| detail["kind"] == "monitoring-enabled"))
            .count(),
        2
    );
    runtime
        .stop_capture_for(&vm.id, CaptureStopReason::MonitoringDisabled)
        .await
        .unwrap();
}

#[tokio::test]
async fn cumulative_capture_totals_survive_repeated_intervals_and_clear_with_history() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 2);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    for (reason, incoming) in [
        (CaptureReason::MonitoringEnabled, 50),
        (CaptureReason::MonitoringLevelChanged, 30),
        (CaptureReason::Recovery, 20),
    ] {
        let mut seeded = Live::default();
        runtime
            .seed_capture_totals(&mut seeded, &owner, &vm.id, None)
            .await
            .unwrap();
        let (capture, _) = detached_for(&runtime, &owner, &vm.id, None, reason, false).await;
        seeded.stats = super::totals::add_stats(
            seeded.base_stats,
            firemage_netmon::Stats {
                bytes_in: incoming,
                denied_bytes: 4,
                denied_packets: 1,
                ..Default::default()
            },
        );
        seeded.counters.entry("allowed".into()).or_default().bytes += incoming;
        *capture.live.lock().unwrap() = seeded;
        runtime.persist_capture_totals(&capture).await.unwrap();
        runtime.persist_capture_totals(&capture).await.unwrap();
        runtime
            .stop_capture_for(
                &vm.id,
                super::reasons::CaptureStopReason::MonitoringDisabled,
            )
            .await
            .unwrap();
    }
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert_eq!(
        (
            summary.allowed_bytes,
            summary.denied_bytes,
            summary.denied_packets
        ),
        (100, 12, 3)
    );
    assert_eq!(
        summary
            .rule_counters
            .iter()
            .find(|counter| counter.label == "allowed")
            .unwrap()
            .bytes,
        100
    );
    runtime.clear_network(&owner, &vm.id, None).await.unwrap();
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert_eq!(
        (
            summary.allowed_bytes,
            summary.denied_bytes,
            summary.denied_packets
        ),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn failed_stop_checkpoint_remains_retryable_without_claiming_capture_is_active() {
    use sea_orm::ConnectionTrait;
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 100);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (capture, _, _rx) = manual_capture(&runtime, &owner, &vm.id, None).await;
    capture.live.lock().unwrap().stats.bytes_in = 50;
    let read_only = |enabled| {
        sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Sqlite,
            format!("PRAGMA query_only = {enabled}"),
        )
    };
    runtime.db.execute(read_only("ON")).await.unwrap();
    assert!(
        runtime
            .stop_capture_for(
                &vm.id,
                super::reasons::CaptureStopReason::MonitoringDisabled
            )
            .await
            .is_err()
    );
    let retained = runtime.capture(&vm.id).unwrap();
    assert!(retained.admission_closed.is_cancelled());
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert!(!summary.active);
    assert_eq!(summary.allowed_bytes, 50);
    runtime.db.execute(read_only("OFF")).await.unwrap();
    assert!(
        runtime
            .clear_all_network_events()
            .await
            .unwrap_err()
            .is::<super::CaptureActive>()
    );
    runtime
        .stop_capture_for(
            &vm.id,
            super::reasons::CaptureStopReason::MonitoringDisabled,
        )
        .await
        .unwrap();
    assert!(runtime.capture(&vm.id).is_none());
    assert_eq!(
        runtime
            .network_summary(&owner, &vm.id, None)
            .await
            .unwrap()
            .allowed_bytes,
        50
    );
}
