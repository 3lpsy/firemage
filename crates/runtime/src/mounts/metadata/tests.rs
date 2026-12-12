use super::{METADATA, Runtime};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn cancelled_blocking_read_retains_its_slot_and_discards_the_late_result() {
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        Default::default(),
    );
    let token = CancellationToken::new();
    let cancellation = token.clone();
    let (started, entered) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let (retired, retirement) = tokio::sync::oneshot::channel();
    struct LateResult(Option<tokio::sync::oneshot::Sender<()>>);
    impl Drop for LateResult {
        fn drop(&mut self) {
            self.0.take().unwrap().send(()).unwrap();
        }
    }
    let task = tokio::spawn(async move {
        runtime
            .mount_metadata_read(
                cancellation,
                tokio::time::Instant::now() + Duration::from_secs(10),
                move || {
                    started.send(()).unwrap();
                    wait.recv().unwrap();
                    Ok(LateResult(Some(retired)))
                },
            )
            .await
    });
    entered.await.unwrap();
    token.cancel();
    assert!(task.await.unwrap().is_err());
    assert!(
        METADATA.available_permits() < 16,
        "a canceled in-flight filesystem call still owns its slot"
    );
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(1), retirement)
        .await
        .unwrap()
        .unwrap();
}
