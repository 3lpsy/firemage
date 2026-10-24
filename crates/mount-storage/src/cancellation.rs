use crate::S3Storage;
use std::{future::Future, time::Duration};

impl S3Storage {
    pub(crate) async fn run_authorized<T>(
        &self,
        operation: impl Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        run_cancellable(operation, || {
            self.authorizer
                .as_ref()
                .is_some_and(|authorizer| authorizer.is_revoked())
        })
        .await
    }
}

// Cancel the whole admitted request, including credential, HTTP body and rate-limit waits.
pub(crate) async fn run_cancellable<T>(
    operation: impl Future<Output = anyhow::Result<T>>,
    is_revoked: impl Fn() -> bool,
) -> anyhow::Result<T> {
    tokio::pin!(operation);
    loop {
        anyhow::ensure!(!is_revoked(), "mount storage lease revoked");
        tokio::select! {
            biased;
            _ = tokio::time::sleep(Duration::from_millis(100)) => {},
            result = &mut operation => {
                anyhow::ensure!(!is_revoked(), "mount storage lease revoked");
                return result;
            }
        }
    }
}
