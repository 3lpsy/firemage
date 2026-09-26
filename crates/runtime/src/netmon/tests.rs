use super::capture::{Capture, Live};
use crate::Runtime;
use firemage_network::MonitorRules;
use firemage_wire::{MonitoringLevel, NetworkEventFilter, NetworkEventKind, VmSpec};
use serde_json::json;
use std::sync::{Arc, Mutex, atomic::AtomicU64};
use tokio_util::sync::CancellationToken;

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
        "rootfs":{"kind":"oci","image":"example/runner:stable"},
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
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let rows = firemage_queries::count_events_in_scope(&runtime.db, owner, vm, run)
        .await
        .unwrap();
    let capture = Arc::new(Capture {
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
            ..Default::default()
        })),
        stop: CancellationToken::new(),
        writer: Mutex::new(None),
    });
    runtime.register_capture(capture.clone(), rx).await.unwrap();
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
    // `replace_rules` zeroed the kernel counters: the next reading is all new.
    live.last.clear();
    super::writer::fold_counters(&mut live, reading(2));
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
    assert_eq!(row.src, Some(std::net::IpAddr::V4(guest)));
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
}
