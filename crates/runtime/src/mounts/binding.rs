use crate::Runtime;
use firemage_mount_types::{
    AttachmentDefinition, Direction, GuestAttachmentConfig, MountDefinition,
};
use std::collections::BTreeSet;

impl Runtime {
    /// The configuration a guest receives for `attachment`, from the mount's current definition.
    pub(crate) async fn guest_attachment_config(
        &self,
        owner: &str,
        attachment: &AttachmentDefinition,
    ) -> anyhow::Result<GuestAttachmentConfig> {
        let definition = self.attached_mount_definition(owner, attachment).await?;
        Ok(GuestAttachmentConfig {
            attachment: attachment.clone(),
            limits: definition.limits,
            include: definition.include,
            ignore: definition.ignore,
        })
    }

    /// Refuses a guest that hides a pattern the mount no longer ignores, such as one restored
    /// from an older snapshot: its scans would report the newly synchronized paths deleted.
    pub(crate) async fn ensure_guest_ignores_current(
        &self,
        owner: &str,
        attachment: &AttachmentDefinition,
        guest: &GuestAttachmentConfig,
    ) -> anyhow::Result<()> {
        let definition = self.attached_mount_definition(owner, attachment).await?;
        firemage_errors::ensure_state!(
            guest.include == definition.include,
            "mount {} include filters changed since this guest booted; stop the VM and start it again",
            definition.name
        );
        ensure_ordered_ignores_current(&guest.filter(), &definition.filter())?;
        let dropped = dropped_ignores(&guest.ignore, &definition.ignore);
        firemage_errors::ensure_state!(
            dropped.is_empty(),
            "mount {} no longer ignores {} since this guest booted; stop the VM and start it again",
            definition.name,
            dropped.join(", ")
        );
        Ok(())
    }

    async fn attached_mount_definition(
        &self,
        owner: &str,
        attachment: &AttachmentDefinition,
    ) -> anyhow::Result<MountDefinition> {
        let write = attachment.direction != Direction::HostToVm;
        let row =
            firemage_queries::mount_for_use(&self.db, owner, &attachment.mount_id, write).await?;
        Ok(serde_json::from_str(&row.spec)?)
    }
}

pub(crate) fn ensure_ordered_ignores_current(
    guest: &firemage_mount_types::MountFilter,
    current: &firemage_mount_types::MountFilter,
) -> anyhow::Result<()> {
    firemage_errors::ensure_state!(
        !(guest.is_ordered_ignore_required() || current.is_ordered_ignore_required())
            || guest.ignore == current.ignore,
        "ordered mount ignore rules changed since this guest booted; stop the VM and start it again"
    );
    Ok(())
}

/// Guest patterns missing from `current`. A guest list that lacks current patterns is safe,
/// since the worker filters guest scans with its own list; a trailing `/` is not significant.
pub(crate) fn dropped_ignores(guest: &[String], current: &[String]) -> Vec<String> {
    let current: BTreeSet<&str> = current.iter().map(|p| p.trim_end_matches('/')).collect();
    guest
        .iter()
        .map(|pattern| pattern.trim_end_matches('/'))
        .filter(|pattern| !current.contains(pattern))
        .map(str::to_owned)
        .collect()
}
