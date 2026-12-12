use super::{RunControl, storage::Storage};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FlushRequest {
    version: u32,
    pub(crate) run_token: String,
    pub(crate) token: String,
    pub(crate) bindings: BTreeMap<String, u64>,
}

impl FlushRequest {
    fn ensure_valid(&self) -> io::Result<()> {
        if self.version != 2
            || !firemage_mount_types::is_sync_token(&self.run_token)
            || !firemage_mount_types::is_sync_token(&self.token)
            || self.bindings.len() > firemage_mount_types::MAX_MOUNT_STATUS_BINDINGS
            || self.bindings.iter().any(|(id, generation)| {
                id.is_empty()
                    || id.len() > 128
                    || id.chars().any(char::is_control)
                    || *generation == 0
            })
        {
            return Err(io::Error::other(
                "invalid final mount synchronization request",
            ));
        }
        Ok(())
    }
}

// The state directory can outlive a boot, and an earlier boot's run can never be adopted again.
pub(super) fn discard(storage: &Storage) -> io::Result<()> {
    let _writer = storage.flush_lock()?;
    storage.remove(c"flush")?;
    storage.remove(c"flushed")
}

impl RunControl {
    pub(crate) fn request_flush(&self) -> io::Result<FlushRequest> {
        let _state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let _writer = self.storage.flush_lock()?;
        let record = self
            .storage
            .load()?
            .filter(|record| record.kernel_boot == self.kernel_boot)
            .ok_or_else(|| io::Error::other("mount run was not adopted"))?;
        let request = FlushRequest {
            version: 2,
            run_token: record.run_token()?.to_owned(),
            token: uuid::Uuid::new_v4().to_string(),
            bindings: record.outbound.clone(),
        };
        self.write_flush(&request, false)?;
        Ok(request)
    }

    // Registry replacement explicitly changes a request's current authorized outbound coverage.
    pub(crate) fn advance_flush(
        &self,
        is_complete: impl FnOnce(&FlushRequest) -> bool,
    ) -> io::Result<()> {
        let state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("mount run lock failed"))?;
        let _writer = self.storage.flush_lock()?;
        let Some(request) = self.read_flush(false)? else {
            return Ok(());
        };
        let Some(record) = state
            .record
            .as_ref()
            .filter(|record| record.progress.run_token.as_deref() == Some(&request.run_token))
        else {
            return Ok(());
        };
        let mut current = request.clone();
        current.bindings = record.outbound.clone();
        if current != request {
            self.write_flush(&current, false)?;
        }
        if is_complete(&current) && self.read_flush(true)?.as_ref() != Some(&current) {
            self.write_flush(&current, true)?;
        }
        Ok(())
    }

    pub(crate) fn read_flush(&self, completed: bool) -> io::Result<Option<FlushRequest>> {
        let Some(bytes) = self
            .storage
            .read(if completed { c"flushed" } else { c"flush" })?
        else {
            return Ok(None);
        };
        let request: FlushRequest = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        request.ensure_valid()?;
        Ok(Some(request))
    }

    pub(crate) fn write_flush(&self, request: &FlushRequest, completed: bool) -> io::Result<()> {
        request.ensure_valid()?;
        self.storage.replace(
            if completed { c"flushed" } else { c"flush" },
            &serde_json::to_vec(request).map_err(io::Error::other)?,
        )
    }
}
