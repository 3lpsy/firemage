use crate::Runtime;
use firemage_mount_types::MountFilter;
use serde::{Deserialize, Serialize};
use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt, path::PathBuf};

const MAX_BYTES: usize = 64 * 1024;
const MAX_TRANSITIONS: usize = 128;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Transition {
    operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    patterns: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filter: Option<MountFilter>,
}

impl Runtime {
    fn ignore_history_path(&self, id: &str) -> PathBuf {
        self.config.data_dir().join("mount-ignore-updates").join(id)
    }

    fn ignore_transitions(&self, id: &str) -> anyhow::Result<Vec<Transition>> {
        firemage_wire::ensure_asset_id(id)?;
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.ignore_history_path(id))
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            file.metadata()?.len() <= MAX_BYTES as u64,
            "mount filter transitions exceed limit"
        );
        let entries: Vec<Transition> = serde_json::from_reader(file)?;
        anyhow::ensure!(
            entries.len() <= MAX_TRANSITIONS,
            "too many mount filter transitions"
        );
        for entry in &entries {
            firemage_wire::ensure_asset_id(&entry.operation)?;
            entry
                .effective()?
                .ensure_valid()
                .map_err(anyhow::Error::msg)?;
        }
        Ok(entries)
    }

    pub(super) fn ensure_ignore_history_capacity(
        &self,
        id: &str,
        filter: &MountFilter,
    ) -> anyhow::Result<()> {
        let mut entries = self.ignore_transitions(id)?;
        entries.push(Transition {
            operation: uuid::Uuid::new_v4().to_string(),
            patterns: None,
            filter: Some(filter.clone()),
        });
        ensure_size(&entries)
    }

    pub(super) fn record_ignore_transition(
        &self,
        id: &str,
        operation: &str,
        filter: &MountFilter,
    ) -> anyhow::Result<()> {
        let mut entries = self.ignore_transitions(id)?;
        if entries.iter().any(|entry| entry.operation == operation) {
            return Ok(());
        }
        entries.push(Transition {
            operation: operation.into(),
            patterns: None,
            filter: Some(filter.clone()),
        });
        ensure_size(&entries)?;
        crate::edit::durable_write(
            &self.ignore_history_path(id),
            &serde_json::to_vec(&entries)?,
        )
    }

    pub(crate) fn pending_ignore_patterns(&self, id: &str) -> anyhow::Result<Vec<MountFilter>> {
        self.ignore_transitions(id)?
            .iter()
            .map(Transition::effective)
            .collect()
    }

    /// Called under mount-config only after the worker has durably applied every queued rule set.
    pub(crate) fn finish_ignore_transitions(&self, id: &str) -> anyhow::Result<()> {
        crate::edit::durable_remove(&self.ignore_history_path(id))
    }
}

fn ensure_size(entries: &[Transition]) -> anyhow::Result<()> {
    firemage_errors::ensure_state!(
        entries.len() <= MAX_TRANSITIONS && serde_json::to_vec(entries)?.len() <= MAX_BYTES,
        "too many pending mount filter changes; start an attached VM to apply them before editing again"
    );
    Ok(())
}

impl Transition {
    fn effective(&self) -> anyhow::Result<MountFilter> {
        match (&self.filter, &self.patterns) {
            (Some(filter), None) => Ok(filter.clone()),
            (None, Some(patterns)) => Ok(MountFilter {
                ignore: patterns.clone(),
                ..Default::default()
            }),
            _ => anyhow::bail!("invalid mount filter transition"),
        }
    }
}
