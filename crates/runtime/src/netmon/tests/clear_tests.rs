use super::*;
use firemage_egress_proxy::EgressSink;

#[tokio::test]
async fn global_clear_refuses_live_history_and_keeps_websocket_updates() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 2);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (capture, _, _rx) = manual_capture(&runtime, &owner, &vm.id, None).await;
    let sink = super::super::RuntimeSink {
        captures: runtime.captures.clone(),
    };
    let id = uuid::Uuid::new_v4().to_string();
    let handle = sink.websocket(websocket_proxy(&vm.id, &id, 1, false));
    runtime.flush_websockets(&capture).await;
    runtime.write_batch(&capture, vec![flow(2000)]).await;
    assert!(capture.live().capped);
    capture.live.lock().unwrap().stats.bytes_in = 70;
    runtime.persist_capture_totals(&capture).await.unwrap();
    let pcap = runtime.pcap_path(&vm.id, None);
    std::fs::create_dir_all(pcap.parent().unwrap()).unwrap();
    std::fs::write(&pcap, b"retained capture bytes").unwrap();
    let filter = NetworkEventFilter::default();
    let before = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();

    let error = runtime.clear_all_network_events().await.unwrap_err();
    assert!(error.is::<super::super::CaptureActive>());
    let after = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&after).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert_eq!(summary.rows, after.total);
    assert_eq!(summary.allowed_bytes, 70);
    assert_eq!(std::fs::read(&pcap).unwrap(), b"retained capture bytes");
    assert_eq!(
        firemage_queries::capture_totals(&runtime.db, &owner, &vm.id, None)
            .await
            .unwrap()
            .allowed_bytes,
        70
    );

    handle.update(websocket_proxy(&vm.id, &id, 3, true));
    runtime.flush_websockets(&capture).await;
    let rows = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();
    let websocket = rows
        .events
        .iter()
        .find(|row| row.kind == NetworkEventKind::Http)
        .unwrap();
    assert_eq!((websocket.bytes_in, websocket.bytes_out), (30, 60));
    assert_eq!(
        websocket.detail.as_ref().unwrap()["websocket"]["state"],
        "closed"
    );
    assert_eq!(rows.total, before.total);

    runtime.stop_capture(&vm.id).await;
    assert_eq!(
        runtime.clear_all_network_events().await.unwrap(),
        rows.total
    );
    assert!(!pcap.exists());
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert_eq!((summary.rows, summary.allowed_bytes), (0, 0));
    let (fresh, _, _rx) = manual_capture(&runtime, &owner, &vm.id, None).await;
    runtime.write_batch(&fresh, vec![flow(3000)]).await;
    let rows = runtime
        .network_events(&owner, &vm.id, &filter)
        .await
        .unwrap();
    assert_eq!(rows.total, 2);
    assert!(
        rows.events
            .iter()
            .any(|row| row.kind == NetworkEventKind::Flow)
    );
    runtime.stop_capture(&vm.id).await;
}

#[tokio::test]
async fn global_clear_waits_for_cancelled_stop_checkpoint() {
    use std::{future::Future, task::Poll};
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let runtime = runtime(dir.path(), db, 10);
    let vm = runtime.define(&owner, spec("persistent")).await.unwrap();
    let (capture, _, _rx) = manual_capture(&runtime, &owner, &vm.id, None).await;
    capture.live.lock().unwrap().stats.bytes_in = 70;
    let checkpoint = capture.checkpoint.lock().await;
    let stopping = {
        let runtime = runtime.clone();
        let id = vm.id.clone();
        tokio::spawn(async move { runtime.stop_capture(&id).await })
    };
    capture.admission_closed.cancelled().await;
    stopping.abort();
    assert!(stopping.await.unwrap_err().is_cancelled());
    assert!(
        runtime.capture(&vm.id).is_some(),
        "the draining capture must remain registered"
    );

    let mut clearing = Box::pin(runtime.clear_all_network_events());
    assert!(
        std::future::poll_fn(|cx| Poll::Ready(clearing.as_mut().poll(cx)))
            .await
            .is_pending()
    );
    drop(checkpoint);
    assert_eq!(clearing.await.unwrap(), 1);
    assert!(runtime.capture(&vm.id).is_none());
    let totals = firemage_queries::capture_totals(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    assert!(
        !totals.recorded,
        "the final stop checkpoint must precede the clear"
    );
    let summary = runtime.network_summary(&owner, &vm.id, None).await.unwrap();
    assert_eq!((summary.rows, summary.allowed_bytes), (0, 0));
}

#[tokio::test]
async fn job_clear_refuses_only_the_run_with_a_failed_stop_checkpoint() {
    use super::super::reasons::CaptureStopReason;
    use firemage_wire::RunState;
    use sea_orm::ConnectionTrait;

    for clear_all_runs in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = owner(&db).await;
        let runtime = runtime(dir.path(), db, 10);
        let vm = runtime.define(&owner, spec("job")).await.unwrap();
        let older = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
            .await
            .unwrap();
        let older = firemage_queries::set_run_state(
            &runtime.db,
            older,
            RunState::Stopped,
            None,
            None,
            Some(firemage_queries::now()),
            None,
        )
        .await
        .unwrap();
        let old_event =
            firemage_queries::event_row(&owner, &vm.id, Some(&older.id), &flow(1000)).unwrap();
        firemage_queries::insert_events(&runtime.db, vec![old_event])
            .await
            .unwrap();
        firemage_queries::set_run_network_totals(&runtime.db, &older.id, 1, 10)
            .await
            .unwrap();
        let run = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
            .await
            .unwrap();
        let (capture, _, _rx) = manual_capture(&runtime, &owner, &vm.id, Some(&run.id)).await;
        runtime.write_batch(&capture, vec![flow(2000)]).await;
        capture.live.lock().unwrap().stats.bytes_in = 30;
        runtime.persist_capture_totals(&capture).await.unwrap();
        capture.live.lock().unwrap().stats.bytes_in = 70;
        for run in [&older.id, &run.id] {
            let pcap = runtime.pcap_path(&vm.id, Some(run));
            std::fs::create_dir_all(pcap.parent().unwrap()).unwrap();
            std::fs::write(pcap, b"retained capture bytes").unwrap();
        }

        let read_only = |enabled| {
            sea_orm::Statement::from_string(
                sea_orm::DatabaseBackend::Sqlite,
                format!("PRAGMA query_only = {enabled}"),
            )
        };
        runtime.db.execute(read_only("ON")).await.unwrap();
        let stopped = runtime
            .stop_capture_for(&vm.id, CaptureStopReason::VmStopped)
            .await;
        runtime.db.execute(read_only("OFF")).await.unwrap();
        assert!(stopped.is_err());
        assert!(capture.admission_closed.is_cancelled());
        assert!(runtime.capture(&vm.id).is_some());
        let run = firemage_queries::set_run_state(
            &runtime.db,
            run,
            RunState::Stopped,
            None,
            None,
            Some(firemage_queries::now()),
            None,
        )
        .await
        .unwrap();
        firemage_queries::set_run_network_totals(&runtime.db, &run.id, 1, 70)
            .await
            .unwrap();
        assert!(
            firemage_queries::active_run(&runtime.db, &owner, &vm.id)
                .await
                .unwrap()
                .is_none()
        );

        for scope in [Some(run.id.as_str()), None] {
            let error = runtime
                .clear_network(&owner, &vm.id, scope)
                .await
                .unwrap_err();
            assert!(error.is::<super::super::CaptureActive>());
        }
        let cleared = runtime
            .clear_network(&owner, &vm.id, Some(&older.id))
            .await
            .unwrap();
        assert_eq!(cleared.deleted, 1);
        assert!(cleared.pcap_removed);
        assert!(!runtime.pcap_path(&vm.id, Some(&older.id)).exists());
        let older = firemage_queries::run(&runtime.db, &owner, &vm.id, &older.id)
            .await
            .unwrap();
        assert_eq!((older.network_rows, older.network_bytes), (0, 0));
        assert_eq!(
            firemage_queries::count_events_in_scope(&runtime.db, &owner, &vm.id, Some(&run.id))
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            firemage_queries::capture_totals(&runtime.db, &owner, &vm.id, Some(&run.id))
                .await
                .unwrap()
                .allowed_bytes,
            30
        );
        assert!(runtime.pcap_path(&vm.id, Some(&run.id)).exists());
        let summary = runtime
            .network_summary(&owner, &vm.id, Some(&run.id))
            .await
            .unwrap();
        assert!(!summary.active);
        assert_eq!((summary.rows, summary.allowed_bytes), (1, 70));

        runtime
            .stop_capture_for(&vm.id, CaptureStopReason::VmStopped)
            .await
            .unwrap();
        assert!(runtime.capture(&vm.id).is_none());
        assert_eq!(
            firemage_queries::capture_totals(&runtime.db, &owner, &vm.id, Some(&run.id))
                .await
                .unwrap()
                .allowed_bytes,
            70
        );
        let scope = if clear_all_runs {
            None
        } else {
            Some(run.id.as_str())
        };
        let cleared = runtime.clear_network(&owner, &vm.id, scope).await.unwrap();
        assert_eq!(cleared.deleted, 1);
        assert!(cleared.pcap_removed);
        runtime
            .stop_capture_for(&vm.id, CaptureStopReason::VmStopped)
            .await
            .unwrap();
        let summary = runtime
            .network_summary(&owner, &vm.id, Some(&run.id))
            .await
            .unwrap();
        assert_eq!((summary.rows, summary.allowed_bytes), (0, 0));
        assert!(
            !firemage_queries::capture_totals(&runtime.db, &owner, &vm.id, Some(&run.id))
                .await
                .unwrap()
                .recorded
        );
        let run = firemage_queries::run(&runtime.db, &owner, &vm.id, &run.id)
            .await
            .unwrap();
        assert_eq!((run.network_rows, run.network_bytes), (0, 0));
    }
}
