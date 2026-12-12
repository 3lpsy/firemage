use super::complete_publication;
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, oneshot};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn cancellation_releases_stop_but_keeps_retirement_behind_admitted_mutation() {
    for disconnect in [false, true] {
        let ports = Arc::new(Mutex::new(()));
        let guard = ports.clone().lock_owned().await;
        let cancel = CancellationToken::new();
        let (started, admitted) = oneshot::channel();
        let (settle, pending) = oneshot::channel();
        let publication = {
            let cancel = cancel.clone();
            tokio::spawn(async move {
                complete_publication(guard, &cancel, async {
                    started.send(()).unwrap();
                    pending.await.unwrap();
                    Ok(())
                })
                .await
            })
        };
        admitted.await.unwrap();
        if disconnect {
            publication.abort();
            assert!(publication.await.unwrap_err().is_cancelled());
        } else {
            cancel.cancel();
            assert!(publication.await.unwrap().unwrap().is_none());
        }
        assert!(
            ports.try_lock().is_err(),
            "listener retirement overtook admitted work"
        );
        settle.send(()).unwrap();
        let _retirement = tokio::time::timeout(Duration::from_secs(1), ports.lock())
            .await
            .expect("settled publication did not release listener retirement");
    }
}
