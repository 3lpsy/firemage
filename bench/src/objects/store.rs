use super::handler::handle;
use super::oracle::{ObjectView, object_oracle};
use super::server::{Handler, Response, Server};
use crate::error::Outcome;
use crate::jsonio::digest_bytes;
use crate::oracle::Snapshot;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub const BUCKET: &str = "files";

pub fn access_key() -> String {
    format!("GK{}", "1".repeat(32))
}

pub fn secret_key() -> String {
    "2".repeat(64)
}

pub(super) struct Item {
    pub(super) path: PathBuf,
    pub(super) etag: String,
    pub(super) metadata: BTreeMap<String, String>,
}

pub(super) struct Upload {
    pub(super) key: String,
    pub(super) parts: BTreeMap<u64, PathBuf>,
    pub(super) metadata: BTreeMap<String, String>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) objects: BTreeMap<String, Item>,
    pub(super) uploads: BTreeMap<String, Upload>,
    pub(super) counts: BTreeMap<String, u64>,
}

pub(super) struct Shared {
    pub(super) root: PathBuf,
    pub(super) state: Mutex<State>,
    pub(super) latency_us: AtomicU64,
    pub(super) fail_completion: AtomicBool,
}

pub(super) fn etag(data: &[u8]) -> String {
    format!("\"{}\"", digest_bytes(data))
}

impl Shared {
    pub(super) fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub(super) fn fresh(&self) -> PathBuf {
        self.root.join(uuid::Uuid::new_v4().simple().to_string())
    }

    /// Stores `data` under `key`, replacing and deleting the previous body file.
    pub(super) fn put(
        &self,
        state: &mut State,
        key: &str,
        data: &[u8],
        metadata: BTreeMap<String, String>,
    ) -> std::io::Result<()> {
        let target = self.fresh();
        fs::write(&target, data)?;
        let item = Item {
            path: target,
            etag: etag(data),
            metadata,
        };
        if let Some(old) = state.objects.insert(key.to_owned(), item) {
            fs::remove_file(old.path)?;
        }
        Ok(())
    }
}

/// A loopback S3 fixture with request counters, fixed latency and an injectable completion failure.
pub struct ObjectStore {
    shared: Arc<Shared>,
    server: Server,
}

impl ObjectStore {
    pub fn start(root: &Path) -> Outcome<Self> {
        fs::create_dir(root)?;
        let shared = Arc::new(Shared {
            root: root.to_path_buf(),
            state: Mutex::default(),
            latency_us: AtomicU64::new(0),
            fail_completion: AtomicBool::new(false),
        });
        let handler_state = Arc::clone(&shared);
        let handler: Handler = Arc::new(move |request| {
            handle(&handler_state, request).unwrap_or_else(|_| Response::new(500, Vec::new()))
        });
        Ok(Self {
            shared,
            server: Server::start(handler)?,
        })
    }

    pub fn endpoint(&self) -> String {
        self.server.endpoint()
    }

    pub fn config(&self) -> Value {
        json!({"endpoint": self.endpoint(), "bucket": BUCKET, "access_key": access_key(), "secret_key": secret_key()})
    }

    pub fn put_file(&self, key: &str, path: &Path) -> Outcome<()> {
        let data = fs::read(path)?;
        let mut state = self.shared.lock();
        self.shared.put(&mut state, key, &data, BTreeMap::new())?;
        Ok(())
    }

    pub fn counts(&self) -> Value {
        json!(self.shared.lock().counts)
    }

    #[cfg(test)]
    pub fn count_of(&self, label: &str) -> u64 {
        self.shared
            .lock()
            .counts
            .get(label)
            .copied()
            .unwrap_or_default()
    }

    pub fn clear_counts(&self) {
        self.shared.lock().counts.clear();
    }

    pub fn set_latency(&self, seconds: f64) {
        self.shared
            .latency_us
            .store((seconds * 1e6) as u64, Ordering::SeqCst);
    }

    pub fn latency_ms(&self) -> Value {
        match self.shared.latency_us.load(Ordering::SeqCst) {
            0 => json!(0),
            micros => json!(micros as f64 / 1000.0),
        }
    }

    pub fn set_fail_completion(&self, enabled: bool) {
        self.shared.fail_completion.store(enabled, Ordering::SeqCst);
    }

    pub fn has_uploads(&self) -> bool {
        !self.shared.lock().uploads.is_empty()
    }

    /// The independent body and metadata oracle over the fixture's stored objects.
    pub fn verify(&self, expected: &Snapshot) -> Outcome<()> {
        let state = self.shared.lock();
        let objects: BTreeMap<String, ObjectView> = state
            .objects
            .iter()
            .map(|(key, item)| {
                (
                    key.clone(),
                    ObjectView {
                        path: item.path.clone(),
                        metadata: item.metadata.clone(),
                    },
                )
            })
            .collect();
        object_oracle(&objects, !state.uploads.is_empty(), expected)
    }

    pub fn close(&mut self) {
        self.server.close();
    }
}
