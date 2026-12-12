use crate::Runtime;
use serde_json::json;

#[tokio::test]
async fn stale_start_intent_cannot_stop_another_process_or_job_run() {
    for changed_run in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
            .await
            .unwrap();
        let socket = directory.path().join("vmm.sock");
        let row = firemage_queries::insert_vm(
            &db,
            &owner.id,
            "replacement",
            json!({"name":"replacement", "kind":"job", "security":{"mode":"trusted"}}).to_string(),
            socket.to_str().unwrap().into(),
        )
        .await
        .unwrap();
        let mut child = crate::vmm_fixture::spawn(&socket, &directory.path().join("unused")).await;
        let pid = child.id().unwrap() as i32;
        let identity = firemage_runtime_process::identity(pid).unwrap();
        firemage_queries::set_process(&db, &row.id, pid, identity.clone())
            .await
            .unwrap();
        let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
        let run = firemage_queries::insert_run(&db, &owner.id, &row.id, None)
            .await
            .unwrap();
        let runtime = Runtime::new(
            db.clone(),
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                allow_trusted_vms: Some(true),
                network_route_table: Some(0),
                ..Default::default()
            },
        );
        let row = runtime
            .set_state(row, "running", None, Some(pid))
            .await
            .unwrap();
        let mut previous = row.clone();
        if !changed_run {
            previous.process_start = Some(format!("{identity}-previous"));
        }
        runtime.save_start_pending(&previous).await.unwrap();
        if changed_run {
            firemage_queries::set_run_state(
                &db,
                run,
                firemage_wire::RunState::Failed,
                None,
                None,
                Some(firemage_queries::now()),
                None,
            )
            .await
            .unwrap();
            firemage_queries::insert_run(&db, &owner.id, &row.id, None)
                .await
                .unwrap();
        }
        drop(runtime);
        let restarted = Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                allow_trusted_vms: Some(true),
                network_route_table: Some(0),
                ..Default::default()
            },
        );
        assert!(!restarted.is_start_pending(&row).await.unwrap());
        let observed = restarted.refresh(row.clone()).await.unwrap();
        assert_eq!(observed.state, "running", "changed_run={changed_run}");
        assert!(firemage_runtime_process::is_alive(pid, &identity));
        child.kill().await.unwrap();
        child.wait().await.unwrap();
    }
}
