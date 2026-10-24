use super::*;
use firemage_wire::RunState;
use serde_json::json;

async fn fixture() -> (DatabaseConnection, String, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let vm = job(&db, &owner, "job").await;
    (db, owner, vm)
}

async fn job(db: &DatabaseConnection, owner: &str, name: &str) -> String {
    let spec = json!({"name":name,"kind":"job"}).to_string();
    crate::insert_vm(db, owner, name, spec, format!("/tmp/{name}.sock"))
        .await
        .unwrap()
        .id
}

async fn finished(db: &DatabaseConnection, owner: &str, vm: &str, state: RunState) -> String {
    let run = crate::insert_run(db, owner, vm, None).await.unwrap();
    crate::set_run_state(db, run, state, None, None, Some(1), None)
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn expired_runs_keep_the_newest_finished_runs_and_skip_active_ones() {
    let (db, owner, vm) = fixture().await;
    for state in [RunState::Stopped, RunState::Failed, RunState::Stopped] {
        finished(&db, &owner, &vm, state).await;
    }
    crate::insert_run(&db, &owner, &vm, None).await.unwrap();
    let other = job(&db, &owner, "other").await;
    finished(&db, &owner, &other, RunState::Stopped).await;
    let numbers = |runs: Vec<vm_runs::Model>| runs.iter().map(|r| r.number).collect::<Vec<_>>();
    for keep in [0, 1] {
        let expired = expired_runs(&db, &owner, &vm, keep).await.unwrap();
        assert_eq!(numbers(expired), [1, 2], "keep {keep}");
    }
    assert!(expired_runs(&db, &owner, &vm, 3).await.unwrap().is_empty());
    assert!(
        expired_runs(&db, &owner, &other, 1)
            .await
            .unwrap()
            .is_empty()
    );
    let stranger = crate::add_user(&db, "stranger".into(), None, true, None)
        .await
        .unwrap()
        .id;
    assert!(
        expired_runs(&db, &stranger, &vm, 1)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn deleting_run_records_leaves_other_runs_and_their_events() {
    let (db, owner, vm) = fixture().await;
    let first = finished(&db, &owner, &vm, RunState::Stopped).await;
    let second = finished(&db, &owner, &vm, RunState::Stopped).await;
    let event: firemage_wire::NetworkEvent = serde_json::from_value(json!({
        "id":0, "at":1, "kind":"flow", "verdict":"allowed", "bytes_in":0, "bytes_out":0
    }))
    .unwrap();
    let rows = [&first, &second]
        .iter()
        .map(|run| crate::event_row(&owner, &vm, Some(run.as_str()), &event).unwrap())
        .collect();
    crate::insert_events(&db, rows).await.unwrap();
    assert_eq!(
        delete_run_records(&db, &owner, &vm, &first).await.unwrap(),
        1
    );
    for (run, events) in [(&first, 0), (&second, 1)] {
        let count = crate::count_events_in_scope(&db, &owner, &vm, Some(run))
            .await
            .unwrap();
        assert_eq!(count, events);
    }
    assert_eq!(crate::runs(&db, &owner, &vm).await.unwrap()[0].id, second);
    assert_eq!(
        delete_run_records(&db, &owner, &vm, &first).await.unwrap(),
        0
    );
}
