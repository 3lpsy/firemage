use crate::Runtime;
use firemage_orm::vm_runs;
use firemage_wire::RunState;
use serde_json::json;

struct Job {
    _directory: tempfile::TempDir,
    runtime: Runtime,
    owner: String,
    id: String,
}

async fn job(keep_latest: Option<u32>) -> Job {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let spec = serde_json::from_value(json!({
        "name":"job", "kind":"job", "security":{"mode":"trusted"}, "keep_latest":keep_latest,
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/runner:stable"}
    }))
    .unwrap();
    let id = runtime.define(&owner, spec).await.unwrap().id;
    Job {
        _directory: directory,
        runtime,
        owner,
        id,
    }
}

impl Job {
    /// A run with a log file and one monitoring row, finished unless `state` is live.
    async fn run(&self, state: RunState) -> vm_runs::Model {
        let db = &self.runtime.db;
        let run = firemage_queries::insert_run(db, &self.owner, &self.id, None)
            .await
            .unwrap();
        let dir = self.runtime.run_directory(&self.id, &run.id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("serial.log"), b"boot").unwrap();
        let event = serde_json::from_value(json!({
            "id":0, "at":1, "kind":"flow", "verdict":"allowed", "bytes_in":0, "bytes_out":0
        }))
        .unwrap();
        let row = firemage_queries::event_row(&self.owner, &self.id, Some(&run.id), &event);
        firemage_queries::insert_events(db, vec![row.unwrap()])
            .await
            .unwrap();
        if !state.is_terminal() {
            return run;
        }
        firemage_queries::set_run_state(db, run, state, None, Some(0), Some(1), None)
            .await
            .unwrap()
    }
    async fn row(&self) -> firemage_orm::vms::Model {
        firemage_queries::vm(&self.runtime.db, &self.owner, &self.id)
            .await
            .unwrap()
    }
    async fn numbers(&self) -> Vec<i32> {
        let runs = firemage_queries::runs(&self.runtime.db, &self.owner, &self.id).await;
        runs.unwrap().iter().map(|run| run.number).collect()
    }
    async fn is_removed(&self, run: &vm_runs::Model) -> bool {
        let events = firemage_queries::count_events_in_scope(
            &self.runtime.db,
            &self.owner,
            &self.id,
            Some(&run.id),
        );
        !self.runtime.run_directory(&self.id, &run.id).exists() && events.await.unwrap() == 0
    }
}

#[tokio::test]
async fn finishing_a_run_keeps_the_newest_finished_runs_and_never_an_active_one() {
    let job = job(Some(2)).await;
    let oldest = job.run(RunState::Stopped).await;
    let failed = job.run(RunState::Failed).await;
    job.run(RunState::Stopped).await;
    job.run(RunState::Running).await;
    // The active run is not counted: runs 3 and 2 are the newest finished ones.
    assert_eq!(job.runtime.prune_runs(&job.row().await).await.unwrap(), 1);
    assert_eq!(job.numbers().await, [4, 3, 2]);
    assert!(job.is_removed(&oldest).await);
    let row = job
        .runtime
        .set_state(job.row().await, "stopped", None, None);
    assert_eq!(row.await.unwrap().state, "stopped");
    assert_eq!(job.numbers().await, [4, 3]);
    assert!(job.is_removed(&failed).await);
}

#[tokio::test]
async fn an_interrupted_removal_finishes_on_the_next_pass_and_repeats_are_no_ops() {
    let job = job(Some(1)).await;
    let interrupted = job.run(RunState::Stopped).await;
    job.run(RunState::Stopped).await;
    // Files go first, so a crash leaves a row without its directory.
    std::fs::remove_dir_all(job.runtime.run_directory(&job.id, &interrupted.id)).unwrap();
    let row = job.row().await;
    assert_eq!(job.runtime.prune_runs(&row).await.unwrap(), 1);
    assert_eq!(job.runtime.prune_runs(&row).await.unwrap(), 0);
    assert_eq!(job.numbers().await, [2]);
    assert!(job.is_removed(&interrupted).await);
}

#[tokio::test]
async fn unset_keep_latest_keeps_every_run() {
    let job = job(None).await;
    for _ in 0..3 {
        job.run(RunState::Stopped).await;
    }
    assert_eq!(job.runtime.prune_runs(&job.row().await).await.unwrap(), 0);
    assert_eq!(job.numbers().await, [3, 2, 1]);
}
