use super::inner::{Inner, Owner, owner_of};
use crate::error::{Failure, Outcome};
use crate::report::progress;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Process-cumulative batch attribution with immutable terminal checkpoint facts.
pub struct BatchTiming {
    pub(super) mode: String,
    pub(super) inner: Mutex<Inner>,
}

impl BatchTiming {
    pub fn new(mode: &str) -> Self {
        Self {
            mode: mode.to_owned(),
            inner: Mutex::new(Inner {
                binding: true,
                retained_bytes: 1024,
                ..Inner::default()
            }),
        }
    }

    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn fail(&self, reason: &str) {
        let mut inner = self.lock();
        if inner.fail(reason) {
            progress(None, json!({"batch_timing": inner.live(None)}));
        }
    }

    pub fn rebind(&self) {
        self.lock().binding = true;
    }

    /// Binds the exact owned processes the probe reports; a retired one must have its final evidence.
    pub fn bind(&self, pids: &Value, coordinator_pid: u64) {
        let mut inner = self.lock();
        if let Err(error) = self.bind_locked(&mut inner, pids, coordinator_pid) {
            inner.fail(&error.message);
        }
    }

    fn bind_locked(&self, inner: &mut Inner, pids: &Value, coordinator_pid: u64) -> Outcome<()> {
        let expected = if self.mode == "protocol" { 2 } else { 1 };
        let list = pids
            .as_array()
            .filter(|list| list.len() == expected)
            .ok_or_else(|| {
                Failure::failed("batch timing requires exact owned process identities")
            })?;
        let mut owned = BTreeMap::new();
        for item in list {
            let role = item["role"].as_str().unwrap_or_default();
            let keys: &[&str] = if role == "endpoint" {
                &["pid", "proc_starttime", "role", "attachment"]
            } else {
                &["pid", "proc_starttime", "role"]
            };
            let valid = item
                .as_object()
                .is_some_and(|object| crate::jsonio::is_keyed_by(object, keys))
                && matches!(role, "coordinator" | "endpoint")
                && item["pid"].as_u64().is_some_and(|pid| pid != 0)
                && item["proc_starttime"].is_u64()
                && (role != "endpoint" || item["attachment"].as_u64() == Some(0));
            if !valid {
                return Err(Failure::failed("invalid owned timing process"));
            }
            let mut entry: Map<String, Value> = item.as_object().cloned().unwrap_or_default();
            entry.insert(
                "attachment".into(),
                if role == "endpoint" {
                    json!(0)
                } else {
                    Value::Null
                },
            );
            owned.insert(owner_of(item), Value::Object(entry));
        }
        let mut roles: Vec<&str> = owned
            .values()
            .map(|item| item["role"].as_str().unwrap_or_default())
            .collect();
        roles.sort_unstable();
        let coordinator = owned
            .values()
            .find(|item| item["role"] == "coordinator")
            .and_then(|item| item["pid"].as_u64());
        if roles
            != (if self.mode == "protocol" {
                vec!["coordinator", "endpoint"]
            } else {
                vec!["coordinator"]
            })
            || coordinator != Some(coordinator_pid)
        {
            return Err(Failure::failed(
                "timing ownership differs from launched coordinator",
            ));
        }
        inner.coordinator_pid = coordinator_pid;
        let retired: Vec<Owner> = inner
            .owned
            .keys()
            .filter(|key| !owned.contains_key(*key))
            .cloned()
            .collect();
        for key in retired {
            if let Some(instance) = inner.by_owner.get(&key).cloned() {
                let Some(stream) = inner.streams.get_mut(&instance) else {
                    inner.fail("retired endpoint has no bound stream");
                    continue;
                };
                stream["retired"] = json!(true);
                if stream["final"].is_null() {
                    inner.fail("endpoint retired without fresh terminal timing");
                }
            }
        }
        inner.owned = owned;
        inner.binding = false;
        for value in std::mem::take(&mut inner.pending).into_values() {
            if let Err(error) = inner.accept(&value) {
                inner.fail(&error.message);
            }
        }
        Ok(())
    }

    pub fn accept(&self, value: &Value) -> Outcome<()> {
        let mut inner = self.lock();
        let result = inner.accept(value);
        progress(None, json!({"batch_timing": inner.live(None)}));
        result
    }
}
