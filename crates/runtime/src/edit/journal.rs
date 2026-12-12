use crate::Runtime;
use anyhow::Context;
use firemage_wire::VmSpec;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Journal {
    pub version: u32,
    pub id: String,
    pub vm: String,
    pub pid: i32,
    pub process_start: String,
    pub run: Option<String>,
    pub before: String,
    pub after: String,
    pub fields: Vec<String>,
    pub previous_mounts: Vec<firemage_wire::AttachmentDefinition>,
    #[serde(default)]
    pub previous_services: Vec<firemage_wire::ServiceAttachment>,
    pub generations: BTreeMap<String, u64>,
    pub synchronized: Vec<String>,
    pub frozen: bool,
    pub force_monitoring: bool,
    pub monitoring_before: Option<firemage_wire::MonitoringSpec>,
    pub monitoring_after: firemage_wire::MonitoringSpec,
    pub error: Option<String>,
}

impl Runtime {
    pub(crate) fn update_journal(&self, id: &str) -> anyhow::Result<Option<Journal>> {
        let path = self.directory(id).join("live-update.json");
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            file.metadata()?.len() <= 1024 * 1024,
            "live update journal exceeds limit"
        );
        let journal: Journal = serde_json::from_reader(file)?;
        anyhow::ensure!(
            journal.version == 1 && journal.vm == id,
            "invalid live update journal"
        );
        Ok(Some(journal))
    }
    pub(crate) fn save_update_journal(&self, journal: &Journal) -> anyhow::Result<()> {
        durable_write(
            &self.directory(&journal.vm).join("live-update.json"),
            &serde_json::to_vec(journal)?,
        )
    }
    pub(crate) fn clear_update_journal(&self, id: &str) -> anyhow::Result<()> {
        durable_remove(&self.directory(id).join("live-update.json"))
    }
    pub(crate) fn ensure_no_pending_update(&self, id: &str) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(
            !self
                .catalog_updates()?
                .iter()
                .any(|update| update.vms.iter().any(|vm| vm.id == id))
                && self.update_journal(id)?.is_none(),
            "VM has an incomplete live update; Refresh to retry it or Stop the VM"
        );
        Ok(())
    }
    pub(crate) async fn new_update_journal(
        &self,
        row: &firemage_orm::vms::Model,
        previous: &VmSpec,
        spec: &VmSpec,
        fields: Vec<String>,
    ) -> anyhow::Result<Journal> {
        let generations = spec
            .mounts
            .iter()
            .filter(|binding| {
                !previous
                    .mounts
                    .iter()
                    .any(|old| old.is_data_binding_equal(binding))
            })
            .map(|binding| {
                (
                    binding.mount_id.clone(),
                    uuid::Uuid::new_v4().as_u64_pair().0.max(1),
                )
            })
            .collect();
        let run = firemage_queries::active_run(&self.db, &row.owner_id, &row.id).await?;
        let monitoring_before = run
            .as_ref()
            .and_then(|run| run.effective_monitoring.as_ref())
            .map(|json| serde_json::from_str(json))
            .transpose()?;
        Ok(Journal {
            version: 1,
            id: uuid::Uuid::new_v4().to_string(),
            vm: row.id.clone(),
            pid: row
                .pid
                .ok_or_else(|| anyhow::anyhow!("missing VMM identity"))?,
            process_start: row
                .process_start
                .clone()
                .ok_or_else(|| anyhow::anyhow!("missing VMM identity"))?,
            run: run.map(|run| run.id),
            before: firemage_wire::vm_spec_revision(previous)?,
            after: firemage_wire::vm_spec_revision(spec)?,
            fields,
            previous_mounts: previous.mounts.clone(),
            previous_services: previous.services.clone(),
            generations,
            synchronized: Vec::new(),
            frozen: false,
            force_monitoring: false,
            monitoring_before,
            monitoring_after: spec.monitoring.clone(),
            error: None,
        })
    }
}

pub(crate) fn durable_write(path: &Path, data: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        data.len() <= 1024 * 1024,
        "live update record exceeds limit"
    );
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("missing update directory"))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let temporary = parent.join(format!(".update-{}", uuid::Uuid::new_v4()));
    let result = (|| -> anyhow::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)?;
        file.write_all(data)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}
pub(crate) fn durable_remove(path: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => std::fs::File::open(path.parent().context("journal has no parent directory")?)?
            .sync_all()?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
