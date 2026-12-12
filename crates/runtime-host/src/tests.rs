use super::*;

#[tokio::test]
async fn detached_mutation_keeps_admission_after_request_cancellation() {
    let gate = OperationGate::default();
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, done) = tokio::sync::oneshot::channel();
    let request = tokio::spawn(gate.enter().unwrap().scope(async move {
        spawn_operation(async move {
            started.send(()).unwrap();
            let _ = done.await;
        })
        .await
        .unwrap();
    }));
    ready.await.unwrap();
    request.abort();
    let _ = request.await;
    let frozen = gate.freeze();
    tokio::pin!(frozen);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), &mut frozen)
            .await
            .is_err()
    );
    assert!(gate.enter().is_err());
    finish.send(()).unwrap();
    let reservation = frozen.await.unwrap();
    assert!(gate.enter().is_err());
    drop(reservation);
    assert!(gate.enter().is_ok());
}

#[tokio::test]
async fn cancelling_reservation_reopens_admission() {
    let gate = OperationGate::default();
    let active = gate.enter().unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), gate.freeze())
            .await
            .is_err()
    );
    assert!(gate.enter().is_ok());
    drop(active);
    assert!(gate.freeze().await.is_ok());
}

#[tokio::test]
async fn cancelled_blocking_work_keeps_admission_until_the_worker_finishes() {
    let gate = OperationGate::default();
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, done) = std::sync::mpsc::channel();
    let request = tokio::spawn(gate.enter().unwrap().scope(async move {
        spawn_blocking_operation(move || {
            started.send(()).unwrap();
            done.recv().unwrap();
        })
        .await
        .unwrap();
    }));
    ready.await.unwrap();
    request.abort();
    let _ = request.await;
    let frozen = gate.freeze();
    tokio::pin!(frozen);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), &mut frozen)
            .await
            .is_err()
    );
    finish.send(()).unwrap();
    assert!(frozen.await.is_ok());
}

#[tokio::test]
async fn lock_history_is_bounded_without_splitting_active_or_queued_locks() {
    use std::sync::Arc;
    use std::time::Duration;

    let locks = Locks::default();
    let held = locks.lock("active").await;
    let waiting = locks.clone();
    let waiter = tokio::spawn(async move { waiting.lock("active").await });
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if Arc::strong_count(locks.0.lock().await.get("active").unwrap()) == 3 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    for index in 0..4096 {
        drop(locks.lock(&format!("missing-{index}")).await);
    }
    assert!(locks.0.lock().await.len() < 2048);
    assert!(locks.try_lock("active").await.is_none());
    assert!(!waiter.is_finished());
    drop(held);
    let acquired = tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .unwrap()
        .unwrap();
    assert!(locks.try_lock("active").await.is_none());
    drop(acquired);
    assert!(locks.try_lock("active").await.is_some());
}

#[test]
fn the_last_holder_unlocks_while_a_copied_descriptor_survives() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("server.lock");
    let lock = DataDirectoryLock::new(std::fs::File::create(&path).unwrap());
    lock.file().try_lock().unwrap();
    // A child forked by another thread holds a copy like this one until it execs.
    let inherited = lock.file().try_clone().unwrap();
    let authority = lock.clone();
    drop(lock);
    assert!(std::fs::File::open(&path).unwrap().try_lock().is_err());
    drop(authority);
    std::fs::File::open(&path).unwrap().try_lock().unwrap();
    drop(inherited);
}
