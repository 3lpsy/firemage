use crate::Runtime;
use firemage_wire::VmAction;
use serde_json::json;

#[tokio::test]
async fn pending_network_repair_cannot_replace_start_or_stop_cleanup_intent() {
    for (state, terminal, pending_start) in [
        ("starting", "failed", false),
        ("stopping", "stopped", false),
        ("running", "failed", true),
        ("stopping", "stopped", true),
    ] {
        for explicit in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
            let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
                .await
                .unwrap();
            let socket = directory.path().join("vmm.sock");
            let row = firemage_queries::insert_vm(
                &db,
                &owner.id,
                "intent",
                json!({"name":"intent","kind":"job",
                    "security":{"mode":"trusted"}})
                .to_string(),
                socket.to_str().unwrap().into(),
            )
            .await
            .unwrap();
            let mut child =
                crate::vmm_fixture::spawn(&socket, &directory.path().join("unused")).await;
            let pid = child.id().unwrap() as i32;
            firemage_queries::set_process(
                &db,
                &row.id,
                pid,
                firemage_runtime_process::identity(pid).unwrap(),
            )
            .await
            .unwrap();
            let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
            let row = firemage_queries::set_vm_state(&db, row, state, None, Some(pid))
                .await
                .unwrap();
            let run = firemage_queries::insert_run(&db, &owner.id, &row.id, None)
                .await
                .unwrap();
            let runtime = Runtime::new(
                db.clone(),
                firemage_config::Server {
                    data_dir: Some(directory.path().into()),
                    allow_trusted_vms: Some(true),
                    // Reject routing locally if the unfixed path reaches quarantine; never run host tools.
                    network_route_table: Some(0),
                    ..Default::default()
                },
            );
            if pending_start {
                runtime.save_start_pending(&row).await.unwrap();
            }
            runtime.mark_egress_pending(&row.id).unwrap();
            if explicit {
                runtime
                    .action(&owner.id, &row.id, VmAction::Refresh)
                    .await
                    .unwrap();
            } else {
                runtime.recover_vm_egress(&owner.id, &row.id).await.unwrap();
            }
            let saved = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
            assert_eq!(saved.state, terminal, "{state}, explicit={explicit}");
            assert!(saved.pid.is_none());
            assert!(!firemage_runtime_process::is_alive(
                pid,
                row.process_start.as_deref().unwrap()
            ));
            child.wait().await.unwrap();
            assert_eq!(
                firemage_queries::run(&db, &owner.id, &row.id, &run.id)
                    .await
                    .unwrap()
                    .state,
                terminal
            );
        }
    }
}
