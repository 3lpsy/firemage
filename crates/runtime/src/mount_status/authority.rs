use crate::Runtime;
use firemage_mount_types::{
    AttachmentDefinition, Direction, MountDefinition, MountErrorCode, MountSource,
};

#[derive(Clone, PartialEq)]
pub(super) struct Authority {
    pub row: Option<firemage_orm::mounts::Model>,
    pub error: Option<MountErrorCode>,
}

impl Runtime {
    // Check grants and static host policy without admitting a worker or connecting a source.
    pub(super) async fn mount_status_authority(
        &self,
        owner: &str,
        attachments: &[AttachmentDefinition],
    ) -> Vec<Authority> {
        let mut result = Vec::with_capacity(attachments.len());
        for attachment in attachments {
            result.push(self.attachment_status_authority(owner, attachment).await);
        }
        result
    }

    async fn attachment_status_authority(
        &self,
        owner: &str,
        attachment: &AttachmentDefinition,
    ) -> Authority {
        let removed = Authority {
            row: None,
            error: Some(MountErrorCode::Removed),
        };
        if self
            .ensure_mount_access_current(owner, &attachment.mount_id)
            .is_err()
        {
            return removed;
        }
        let Ok(row) = firemage_queries::mount_for_use(
            &self.db,
            owner,
            &attachment.mount_id,
            attachment.direction != Direction::HostToVm,
        )
        .await
        else {
            return removed;
        };
        let valid = async {
            let mut definition: MountDefinition = serde_json::from_str(&row.spec)?;
            let identity = if matches!(definition.source, MountSource::Local { .. }) {
                let runtime = self.clone();
                let owner = row.owner_id.clone();
                let handle = tokio::runtime::Handle::current();
                super::blocking::read(move || {
                    handle.block_on(runtime.validate_mount_source(&owner, &mut definition))
                })
                .await?
            } else {
                self.validate_mount_source(&row.owner_id, &mut definition)
                    .await?
            };
            firemage_errors::ensure_state!(
                identity == row.source_identity,
                "mount source identity changed"
            );
            anyhow::Ok(())
        }
        .await;
        Authority {
            row: Some(row),
            error: valid.err().map(|_| MountErrorCode::SourceUnavailable),
        }
    }
}
