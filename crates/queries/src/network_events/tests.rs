use super::*;
use crate::DatabaseConnection;
use firemage_wire::{NetworkEvent, NetworkEventFilter, NetworkEventKind, Verdict};
use sea_orm::ActiveModelTrait;
use serde_json::json;

#[path = "tests/page_tests.rs"]
mod page_tests;

const OWNER: &str = "0e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b";
const OTHER: &str = "1e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b";
const VM: &str = "2e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b";
const VM2: &str = "3e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b";
const RUN: &str = "4e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b";
const RUN2: &str = "5e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b";

async fn db() -> DatabaseConnection {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    for (id, name) in [(OWNER, "owner"), (OTHER, "other")] {
        firemage_orm::users::ActiveModel {
            id: sea_orm::Set(id.into()),
            username: sea_orm::Set(name.into()),
            password_hash: sea_orm::Set(None),
            admin: sea_orm::Set(false),
            disabled: sea_orm::Set(false),
            oidc_subject: sea_orm::Set(None),
            oidc_issuer: sea_orm::Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
    }
    db
}

fn event(at: i64, kind: NetworkEventKind, verdict: Verdict, host: &str) -> NetworkEvent {
    NetworkEvent {
        id: 0,
        at,
        run: None,
        kind,
        proto: Some("tcp".into()),
        src: Some("172.30.0.2".parse().unwrap()),
        src_port: Some(40000),
        dst: Some("198.51.100.7".parse().unwrap()),
        dst_port: Some(443),
        host: (!host.is_empty()).then(|| host.to_owned()),
        method: None,
        path: Some("/v1/items?limit&token".into()),
        status: Some(200),
        rule: None,
        verdict,
        reason: None,
        bytes_in: 100,
        bytes_out: 40,
        duration_ms: Some(12),
        headers: Some([("authorization".to_owned(), "<redacted>".to_owned())].into()),
        detail: Some(json!({"packets": 3})),
    }
}

async fn seed(db: &DatabaseConnection) {
    let mut rows = Vec::new();
    for i in 0..6 {
        rows.push(
            event_row(
                OWNER,
                VM,
                Some(RUN),
                &event(
                    1000 + i,
                    NetworkEventKind::Http,
                    Verdict::Allowed,
                    "api.example.com",
                ),
            )
            .unwrap(),
        );
    }
    rows.push(
        event_row(
            OWNER,
            VM,
            Some(RUN),
            &event(2000, NetworkEventKind::Drop, Verdict::Denied, ""),
        )
        .unwrap(),
    );
    rows.push(
        event_row(
            OWNER,
            VM,
            Some(RUN),
            &event(2001, NetworkEventKind::Marker, Verdict::Unknown, ""),
        )
        .unwrap(),
    );
    rows.push(
        event_row(
            OWNER,
            VM,
            Some(RUN2),
            &event(
                3000,
                NetworkEventKind::Flow,
                Verdict::Allowed,
                "cdn_example.net",
            ),
        )
        .unwrap(),
    );
    rows.push(
        event_row(
            OTHER,
            VM2,
            None,
            &event(
                4000,
                NetworkEventKind::Flow,
                Verdict::Allowed,
                "other.example",
            ),
        )
        .unwrap(),
    );
    assert_eq!(insert_events(db, rows).await.unwrap(), 10);
}

#[tokio::test]
async fn list_is_owner_scoped_filtered_and_paginated_by_id() {
    let db = db().await;
    seed(&db).await;
    let all = network_events(&db, OWNER, VM, &NetworkEventFilter::default())
        .await
        .unwrap();
    assert_eq!(all.total, 9);
    assert!(all.events.windows(2).all(|pair| pair[0].id > pair[1].id));
    assert_eq!(
        all.events[0].headers.as_ref().unwrap()["authorization"],
        "<redacted>"
    );
    assert_eq!(
        network_events(&db, OTHER, VM, &NetworkEventFilter::default())
            .await
            .unwrap()
            .total,
        0
    );
    let run = NetworkEventFilter {
        run: Some(RUN.into()),
        ..Default::default()
    };
    assert_eq!(network_events(&db, OWNER, VM, &run).await.unwrap().total, 8);
    let kinds = NetworkEventFilter {
        kind: Some("flow,drop".into()),
        ..Default::default()
    };
    assert_eq!(
        network_events(&db, OWNER, VM, &kinds).await.unwrap().total,
        2
    );
    let denied = NetworkEventFilter {
        verdict: Some(Verdict::Denied),
        ..Default::default()
    };
    assert_eq!(
        network_events(&db, OWNER, VM, &denied).await.unwrap().total,
        1
    );
    // `_` and `%` are literal in the text filter.
    let q = |text: &str| NetworkEventFilter {
        q: Some(text.into()),
        ..Default::default()
    };
    assert_eq!(
        network_events(&db, OWNER, VM, &q("cdn_example"))
            .await
            .unwrap()
            .total,
        1
    );
    assert_eq!(
        network_events(&db, OWNER, VM, &q("cdn%example"))
            .await
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        network_events(&db, OWNER, VM, &q("api.example"))
            .await
            .unwrap()
            .total,
        6
    );
    assert_eq!(
        network_events(&db, OWNER, VM, &q("?limit"))
            .await
            .unwrap()
            .total,
        9
    );
    let port = NetworkEventFilter {
        port: Some(443),
        ..Default::default()
    };
    assert_eq!(
        network_events(&db, OWNER, VM, &port).await.unwrap().total,
        9
    );
    let window = NetworkEventFilter {
        since: Some(2000),
        until: Some(3000),
        ..Default::default()
    };
    assert_eq!(
        network_events(&db, OWNER, VM, &window).await.unwrap().total,
        3
    );
    let mut page = NetworkEventFilter {
        limit: Some(4),
        ..Default::default()
    };
    let first = network_events(&db, OWNER, VM, &page).await.unwrap();
    assert_eq!(first.events.len(), 4);
    page.before = first.next_before;
    let second = network_events(&db, OWNER, VM, &page).await.unwrap();
    assert_eq!(second.events.len(), 4);
    assert!(second.events.iter().all(|e| e.id < first.events[3].id));
    page.before = second.next_before;
    let third = network_events(&db, OWNER, VM, &page).await.unwrap();
    assert_eq!((third.events.len(), third.next_before), (1, None));
    let bad = NetworkEventFilter {
        kind: Some("bogus".into()),
        ..Default::default()
    };
    assert!(network_events(&db, OWNER, VM, &bad).await.is_err());
}

#[tokio::test]
async fn summary_aggregates_and_traffic_group_by_vm() {
    let db = db().await;
    seed(&db).await;
    let summary = network_summary(&db, OWNER, VM, Some(RUN)).await.unwrap();
    assert_eq!((summary.rows, summary.markers), (8, 1));
    assert_eq!(summary.by_kind["http"], 6);
    assert_eq!(summary.by_verdict["allowed"], 6);
    assert_eq!(summary.allowed_bytes, 6 * 140);
    assert_eq!((summary.denied_packets, summary.denied_bytes), (3, 140));
    assert_eq!(summary.top_hosts[0].0, "api.example.com");
    assert_eq!(
        (summary.first_at, summary.last_at),
        (Some(1000), Some(2001))
    );
    assert_eq!(kind_counts(&summary)[&NetworkEventKind::Drop], 1);
    let vms = [
        (VM.to_owned(), "vm".to_owned()),
        (VM2.to_owned(), "vm2".to_owned()),
    ];
    let (per_vm, top, denied) = network_traffic(&db, &vms, 0, 5000).await.unwrap();
    assert_eq!(per_vm[0].rows, 8);
    assert_eq!(per_vm[0].denied, 1);
    assert_eq!(per_vm[1].bytes_in, 100);
    assert_eq!(denied, 1);
    assert_eq!(top[0].0, "api.example.com");
    let (later, _, _) = network_traffic(&db, &vms, 3500, 5000).await.unwrap();
    assert_eq!((later[0].rows, later[1].rows), (0, 1));
    assert!(network_traffic(&db, &vms, 10, 5).await.is_err());
}

#[tokio::test]
async fn clears_scope_by_run_vm_and_globally_and_batches_large_inserts() {
    let db = db().await;
    seed(&db).await;
    assert_eq!(
        count_events_in_scope(&db, OWNER, VM, Some(RUN))
            .await
            .unwrap(),
        8
    );
    assert_eq!(delete_events(&db, OWNER, VM, Some(RUN)).await.unwrap(), 8);
    assert_eq!(
        delete_events(&db, OTHER, VM, None).await.unwrap(),
        0,
        "other owner deletes nothing"
    );
    assert_eq!(delete_vm_events(&db, OWNER, VM).await.unwrap(), 1);
    assert_eq!(delete_all_events(&db).await.unwrap(), 1);
    let rows: Vec<_> = (0..1200)
        .map(|i| {
            event_row(
                OWNER,
                VM,
                None,
                &event(i, NetworkEventKind::Flow, Verdict::Allowed, "h"),
            )
            .unwrap()
        })
        .collect();
    assert_eq!(insert_events(&db, rows).await.unwrap(), 1200);
    assert_eq!(
        count_events_in_scope(&db, OWNER, VM, None).await.unwrap(),
        1200
    );
    assert!(
        event_row(
            "bad",
            VM,
            None,
            &event(0, NetworkEventKind::Flow, Verdict::Allowed, "")
        )
        .is_err()
    );
    assert!(delete_events(&db, OWNER, VM, Some("../x")).await.is_err());
}

async fn websocket_vm(db: &DatabaseConnection, id: &str, owner: &str) {
    use sea_orm::Set;
    firemage_orm::vms::ActiveModel {
        id: Set(id.into()),
        owner_id: Set(owner.into()),
        name: Set("websocket".into()),
        spec: Set("{}".into()),
        socket: Set(format!("/tmp/{id}.sock")),
        state: Set("defined".into()),
        error: Set(None),
        pid: Set(None),
        process_start: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
}

fn websocket_event(id: &str, revision: u64, terminal: bool) -> NetworkEvent {
    use firemage_wire::{WebSocketSession, WebSocketState, WebSocketTermination};
    let mut event = event(
        1000,
        NetworkEventKind::Http,
        Verdict::Allowed,
        "events.example.com",
    );
    event.status = Some(101);
    event.bytes_in = revision * 10;
    event.bytes_out = revision * 20;
    event.duration_ms = Some(revision * 100);
    event.detail = Some(
        json!({"protocol":"websocket", "websocket": WebSocketSession {
            session_id: id.into(), revision, started_at_ms: 1000, updated_at_ms: 1000 + revision as i64 * 100,
            state: if terminal { WebSocketState::Closed } else { WebSocketState::Open },
            termination: terminal.then_some(WebSocketTermination::PeerEof),
        }}),
    );
    event
}

#[tokio::test]
async fn websocket_cumulative_updates_keep_one_row_and_reject_stale_or_cross_scope_updates() {
    let db = db().await;
    websocket_vm(&db, VM, OWNER).await;
    websocket_vm(&db, VM2, OTHER).await;
    let first_run = crate::insert_run(&db, OWNER, VM, None).await.unwrap();
    let second_run = crate::insert_run(&db, OWNER, VM, None).await.unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let initial = websocket_event(&id, 1, false);
    assert_eq!(
        write_websocket_event(&db, OWNER, VM, Some(&first_run.id), &initial, true)
            .await
            .unwrap(),
        WebSocketWrite::Inserted
    );
    let updated = websocket_event(&id, 3, false);
    assert_eq!(
        write_websocket_event(&db, OWNER, VM, Some(&first_run.id), &updated, false)
            .await
            .unwrap(),
        WebSocketWrite::Updated
    );
    assert_eq!(
        write_websocket_event(&db, OWNER, VM, Some(&first_run.id), &initial, false)
            .await
            .unwrap(),
        WebSocketWrite::Ignored
    );
    assert_eq!(
        write_websocket_event(&db, OWNER, VM, Some(&second_run.id), &updated, true)
            .await
            .unwrap(),
        WebSocketWrite::Ignored
    );
    assert_eq!(
        write_websocket_event(&db, OWNER, VM, None, &updated, true)
            .await
            .unwrap(),
        WebSocketWrite::Ignored
    );
    assert!(
        write_websocket_event(&db, OTHER, VM, Some(&first_run.id), &updated, true)
            .await
            .is_err()
    );
    assert!(
        write_websocket_event(&db, OTHER, VM2, Some(&first_run.id), &updated, true)
            .await
            .is_err()
    );
    let mut regressed = websocket_event(&id, 4, false);
    regressed.bytes_in = 0;
    assert_eq!(
        write_websocket_event(&db, OWNER, VM, Some(&first_run.id), &regressed, false)
            .await
            .unwrap(),
        WebSocketWrite::Ignored
    );
    let closed = websocket_event(&id, 5, true);
    write_websocket_event(&db, OWNER, VM, Some(&first_run.id), &closed, false)
        .await
        .unwrap();
    assert_eq!(
        write_websocket_event(
            &db,
            OWNER,
            VM,
            Some(&first_run.id),
            &websocket_event(&id, 6, false),
            false
        )
        .await
        .unwrap(),
        WebSocketWrite::Ignored
    );
    let rows = network_events(&db, OWNER, VM, &NetworkEventFilter::default())
        .await
        .unwrap();
    assert_eq!(rows.total, 1);
    assert_eq!(rows.events[0].bytes_in, 50);
    assert_eq!(rows.events[0].bytes_out, 100);
    let summary = network_summary(&db, OWNER, VM, Some(&first_run.id))
        .await
        .unwrap();
    assert_eq!(summary.allowed_bytes, 150);
    assert_eq!(summary.rows, 1);
    assert_eq!(interrupt_websocket_events(&db).await.unwrap(), 0);
}

#[tokio::test]
async fn websocket_filters_include_denials_and_recovery_preserves_last_counters() {
    use firemage_wire::NetworkProtocol;
    let db = db().await;
    websocket_vm(&db, VM, OWNER).await;
    let id = uuid::Uuid::new_v4().to_string();
    let open = websocket_event(&id, 1, false);
    assert_eq!(
        write_websocket_event(&db, OWNER, VM, None, &open, false)
            .await
            .unwrap(),
        WebSocketWrite::Ignored
    );
    write_websocket_event(&db, OWNER, VM, None, &open, true)
        .await
        .unwrap();
    let mut denied = event(
        2000,
        NetworkEventKind::Http,
        Verdict::Denied,
        "events.example.com",
    );
    denied.detail = Some(json!({"protocol":"websocket"}));
    let mut plain = event(
        3000,
        NetworkEventKind::Http,
        Verdict::Allowed,
        "api.example.com",
    );
    plain.detail = None;
    insert_events(
        &db,
        vec![
            event_row(OWNER, VM, None, &denied).unwrap(),
            event_row(OWNER, VM, None, &plain).unwrap(),
        ],
    )
    .await
    .unwrap();
    let ws = NetworkEventFilter {
        protocol: Some(NetworkProtocol::WebSocket),
        ..Default::default()
    };
    let http = NetworkEventFilter {
        protocol: Some(NetworkProtocol::Http),
        ..Default::default()
    };
    assert_eq!(network_events(&db, OWNER, VM, &ws).await.unwrap().total, 2);
    assert_eq!(
        network_events(&db, OWNER, VM, &http).await.unwrap().total,
        1
    );
    assert_eq!(interrupt_websocket_events(&db).await.unwrap(), 1);
    assert_eq!(interrupt_websocket_events(&db).await.unwrap(), 0);
    let rows = network_events(&db, OWNER, VM, &ws).await.unwrap();
    let interrupted = rows
        .events
        .iter()
        .find(|event| event.status == Some(101))
        .unwrap();
    assert_eq!(interrupted.bytes_in, 10);
    assert_eq!(
        interrupted.detail.as_ref().unwrap()["websocket"]["state"],
        "interrupted"
    );
    assert_eq!(
        interrupted.detail.as_ref().unwrap()["websocket"]["termination"],
        "process_exit"
    );
}
