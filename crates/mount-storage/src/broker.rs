use crate::S3Storage;
use firemage_mount_types::{Entry, Manifest, RelativePath};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

/// Revocation updates this parent-owned epoch; a worker journal cannot authorize requests.
#[derive(Clone)]
pub struct StorageLease {
    epoch: Arc<AtomicU64>,
}
impl StorageLease {
    pub fn new(epoch: u64) -> anyhow::Result<Self> {
        anyhow::ensure!(epoch > 0, "invalid storage lease epoch");
        Ok(Self {
            epoch: Arc::new(AtomicU64::new(epoch)),
        })
    }
    pub fn revoke(&self) {
        self.epoch.store(0, Ordering::Release);
    }
    pub fn ensure_current(&self, epoch: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            epoch > 0 && self.epoch.load(Ordering::Acquire) == epoch,
            "storage lease revoked"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerRequest {
    pub epoch: u64,
    pub operation: BrokerOperation,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
pub enum BrokerOperation {
    Scan,
    Read {
        path: RelativePath,
        expected: Entry,
    },
    Apply {
        path: RelativePath,
        expected: Option<Entry>,
        desired: Entry,
    },
    Remove {
        path: RelativePath,
        expected: Entry,
    },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "kebab-case")]
pub enum BrokerResponse {
    Scanned { manifest: Manifest },
    Complete,
}

/// Only the trusted parent holds this object. Data streams are already frame-bounded by transport.
pub struct StorageBroker {
    storage: S3Storage,
    lease: StorageLease,
}
impl StorageBroker {
    pub fn new(storage: S3Storage, lease: StorageLease) -> anyhow::Result<Self> {
        lease.ensure_current(storage.grant().epoch)?;
        Ok(Self { storage, lease })
    }
    pub async fn execute(
        &self,
        request: BrokerRequest,
        input: &mut dyn std::io::Read,
        output: &mut dyn std::io::Write,
    ) -> anyhow::Result<BrokerResponse> {
        self.lease.ensure_current(request.epoch)?;
        anyhow::ensure!(
            request.epoch == self.storage.grant().epoch,
            "wrong storage lease"
        );
        let result = crate::cancellation::run_cancellable(
            self.storage.run_authorized(async {
                Ok(match request.operation {
                    BrokerOperation::Scan => BrokerResponse::Scanned {
                        manifest: self.storage.scan().await?,
                    },
                    BrokerOperation::Read { path, expected } => {
                        self.storage.read(&path, &expected, output).await?;
                        BrokerResponse::Complete
                    }
                    BrokerOperation::Apply {
                        path,
                        expected,
                        desired,
                    } => {
                        self.storage
                            .apply(&path, expected.as_ref(), &desired, input)
                            .await?;
                        BrokerResponse::Complete
                    }
                    BrokerOperation::Remove { path, expected } => {
                        self.storage.remove(&path, &expected).await?;
                        BrokerResponse::Complete
                    }
                })
            }),
            || self.lease.ensure_current(request.epoch).is_err(),
        )
        .await?;
        self.lease.ensure_current(request.epoch)?;
        Ok(result)
    }
}
