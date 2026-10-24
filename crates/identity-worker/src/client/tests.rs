use super::*;

#[tokio::test]
async fn reaping_an_exited_worker_releases_capacity_with_retained_handles() {
    let slots = Arc::new(tokio::sync::Semaphore::new(1));
    let permit = slots.clone().try_acquire_owned().unwrap();
    let mut child = std::process::Command::new("/bin/true").spawn().unwrap();
    assert!(child.wait().unwrap().success());
    let (socket, _peer) = UnixDatagram::pair().unwrap();
    let (events, _) = tokio::sync::broadcast::channel(1);
    let worker = Worker(Arc::new(Inner {
        completion: Default::default(),
        channel: Arc::new(Channel::new(socket).unwrap()),
        events,
        process: Mutex::new(Some(Process {
            worker: Some(WorkerProcess { child, relay: None }),
            permit: Some(permit),
        })),
        cancel: CancellationToken::new(),
    }));
    let retained = worker.clone();
    assert!(!worker.is_alive());
    assert!(slots.try_acquire().is_err());
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(worker.stop(), retained.stop());
    })
    .await
    .unwrap();
    assert!(slots.try_acquire().is_ok());
    assert!(!retained.is_alive());
}
