use super::*;
use std::future::{Future, poll_fn};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

struct Authorization {
    revoked: AtomicBool,
    observer: Arc<fixture::Observer>,
    gate_after_gets: AtomicU64,
    entered: Notify,
    resume: Notify,
    resumed: AtomicBool,
}
#[async_trait::async_trait]
impl RequestAuthorizer for Authorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_revoked(), "revoked");
        let after = self.gate_after_gets.load(Ordering::Acquire);
        if after != u64::MAX
            && self.observer.counts().await.body_gets > after
            && self
                .gate_after_gets
                .compare_exchange(after, u64::MAX, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            self.entered.notify_one();
            self.resume.notified().await;
            self.resumed.store(true, Ordering::Release);
        }
        Ok(())
    }
    fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }
}

#[tokio::test]
async fn scan_payload_is_rate_limited_and_revocation_interrupts_async_wait() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    let rate = 64 * 1024;
    grant.limits.max_bytes_per_second = rate;
    let observer = Arc::new(observer);
    let authorization = Arc::new(Authorization {
        revoked: AtomicBool::new(false),
        observer: observer.clone(),
        gate_after_gets: AtomicU64::new(u64::MAX),
        entered: Notify::new(),
        resume: Notify::new(),
        resumed: AtomicBool::new(false),
    });
    let storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap()
    .with_authorizer(authorization.clone());
    let data = vec![42; rate as usize];
    observer.insert_raw("shared/file", &data).await;
    let start = Instant::now();
    let manifest = storage.scan().await.unwrap();
    // Allow the full 100 ms idle credit and 2 ms of timer granularity.
    let minimum = Duration::from_secs_f64(data.len() as f64 / rate as f64)
        - Duration::from_millis(100)
        - Duration::from_millis(2);
    assert!(start.elapsed() >= minimum);
    let path = RelativePath::new(b"file".as_slice()).unwrap();
    assert_eq!(manifest.len(), 1);
    assert_eq!(manifest[&path], file(&data));
    let gets = observer.counts().await.body_gets;
    assert_eq!(gets, 1);
    authorization.gate_after_gets.store(gets, Ordering::Release);
    let mut output = Vec::new();
    {
        let read = storage.run_authorized(storage.read(&path, &manifest[&path], &mut output));
        tokio::pin!(read);
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::select! {
                biased;
                result = &mut read => panic!("read completed before payload gate: {result:?}"),
                _ = authorization.entered.notified() => {},
            }
        })
        .await
        .unwrap();
        assert!(!authorization.resumed.load(Ordering::Acquire));
        // The next authorization check after GET is at a ready hash block, before reserve.
        assert!(
            storage.transfer_rate.reserve((rate * 10) as usize).unwrap() > Duration::from_secs(9)
        );
        authorization.resume.notify_one();
        poll_fn(|context| {
            assert!(read.as_mut().poll(context).is_pending());
            Poll::Ready(())
        })
        .await;
        assert!(authorization.resumed.load(Ordering::Acquire));
        assert!(storage.transfer_rate.reserve(0).unwrap() > Duration::from_secs(2));
        authorization.revoked.store(true, Ordering::Release);
        let error = tokio::time::timeout(Duration::from_secs(2), &mut read)
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.to_string(), "mount storage lease revoked");
    }
    assert!(output.is_empty());
    assert_eq!(observer.counts().await.body_gets, gets + 1);
    task.abort();
}
