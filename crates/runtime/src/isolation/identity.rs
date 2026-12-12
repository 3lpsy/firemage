use crate::Runtime;
use anyhow::Context;
use std::{collections::HashSet, os::unix::fs::OpenOptionsExt, path::Path};
impl Runtime {
    pub(crate) fn jail_uid(&self, id: &str) -> anyhow::Result<u32> {
        let base = self.config.jailer_uid_base.context(
            "jailed VMs require an explicitly reserved jailer_uid_base and jailer_uid_count",
        )?;
        let count = self
            .config
            .jailer_uid_count
            .context("missing jailer_uid_count")?;
        self.config.validate()?;
        firemage_runtime_host_checks::ensure_reserved_range(base, count)?;
        let directory = self.config.data_dir().join("jailer-identities");
        std::fs::create_dir_all(&directory)?;
        firemage_runtime_host_checks::ensure_trusted_path(&directory)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(directory.join(".lock"))?;
        lock.lock()?;
        let record = directory.join(id);
        if record.exists() {
            let uid: u32 = std::fs::read_to_string(record)?.trim().parse()?;
            anyhow::ensure!(
                (base..base + count).contains(&uid),
                "persisted VM UID falls outside configured reserved range"
            );
            return Ok(uid);
        }
        let used = reserved_uids(&directory)?;
        let uid = (base..base + count)
            .find(|uid| !used.contains(uid))
            .context("reserved jailer identity range is exhausted")?;
        firemage_config::write_private(&record, uid.to_string().as_bytes())?;
        Ok(uid)
    }
    /// Already reserved jail identity, if any; never allocates or touches the lock.
    pub(crate) fn jail_uid_reserved(&self, id: &str) -> anyhow::Result<Option<u32>> {
        let record = self.config.data_dir().join("jailer-identities").join(id);
        match std::fs::read_to_string(record) {
            Ok(text) => Ok(Some(text.trim().parse()?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}
/// UIDs reserved in `jailer-identities/`. Only `<vm id>` files holding a `u32` count; strays
/// such as an unrenamed temp file are logged and skipped, since they never were reservations.
pub(super) fn reserved_uids(directory: &Path) -> anyhow::Result<HashSet<u32>> {
    let mut used = HashSet::new();
    for item in std::fs::read_dir(directory)? {
        let item = item?;
        if item.file_name() == ".lock" {
            continue;
        }
        let name = item.file_name();
        let uid = match name.to_str() {
            Some(name) if firemage_wire::ensure_asset_id(name).is_ok() => {
                std::fs::read_to_string(item.path())?
                    .trim()
                    .parse::<u32>()
                    .ok()
            }
            _ => None,
        };
        match uid {
            Some(uid) => {
                used.insert(uid);
            }
            None => {
                tracing::debug!(path = %item.path().display(), "ignoring stray jailer identity entry")
            }
        }
    }
    Ok(used)
}
