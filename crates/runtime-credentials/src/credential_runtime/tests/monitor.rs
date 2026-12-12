use super::*;

#[tokio::test]
async fn crashed_manual_worker_is_reaped_while_waiting_for_another_unlock() {
    let (_directory, runtime, _owner, identity, vms) = fixture().await;
    assert_eq!(identity.active.unlock_mode, UnlockMode::Manual);
    let worker = attach(&runtime, &vms[0], &identity).await;
    worker.alive.store(false, Ordering::Release);
    worker.allow_stop();
    runtime.observe_credential_worker(
        &vms[0],
        &identity,
        &Worker::Test(worker.clone()),
        None,
        None,
        Default::default(),
    );
    let _reaped = tokio::time::timeout(std::time::Duration::from_secs(1), worker.started.acquire())
        .await
        .expect("dead manual worker must release process capacity before another unlock")
        .unwrap();
    assert_eq!(runtime.credential_runtime.active.lock().await.len(), 1);
}
