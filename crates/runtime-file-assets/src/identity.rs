use firemage_wire::VmSpec;
use std::collections::HashSet;

/// Legacy same-VM edits keep matching bindings; a persisted detach discards their identity.
pub fn normalize_attachment_ids(
    spec: &mut VmSpec,
    previous: Option<&VmSpec>,
) -> anyhow::Result<()> {
    let mut supplied = HashSet::new();
    for id in spec
        .attachments
        .iter()
        .filter_map(|attachment| attachment.attachment_id.as_ref())
    {
        firemage_errors::ensure_valid!(supplied.insert(id), "duplicate attachment_id");
    }
    let mut used = HashSet::new();
    for attachment in &mut spec.attachments {
        if let Some(id) = &attachment.attachment_id {
            firemage_wire::ensure_asset_id(id)?;
            if let Some(previous) = previous {
                let old = previous
                    .attachments
                    .iter()
                    .find(|old| old.attachment_id.as_ref() == Some(id))
                    .ok_or_else(|| {
                        firemage_errors::invalid!("attachment_id is not part of this VM")
                    })?;
                if old.asset_id != attachment.asset_id
                    || old.destination != attachment.destination
                    || old.uid != attachment.uid
                    || old.gid != attachment.gid
                    || old.mode != attachment.mode
                    || old.install != attachment.install
                    || old.directory_mode != attachment.directory_mode
                {
                    attachment.attachment_id = Some(uuid::Uuid::new_v4().to_string());
                }
            } else {
                attachment.attachment_id = None;
            }
        }
        if attachment.attachment_id.is_none() {
            attachment.attachment_id = previous
                .and_then(|previous| {
                    previous
                        .attachments
                        .iter()
                        .find(|old| {
                            old.asset_id == attachment.asset_id
                                && old.destination == attachment.destination
                                && old.uid == attachment.uid
                                && old.gid == attachment.gid
                                && old.mode == attachment.mode
                                && old.install == attachment.install
                                && old.directory_mode == attachment.directory_mode
                        })
                        .and_then(|old| old.attachment_id.clone())
                })
                .or_else(|| Some(uuid::Uuid::new_v4().to_string()));
        }
        firemage_errors::ensure_valid!(
            used.insert(attachment.attachment_id.clone()),
            "duplicate attachment_id"
        );
    }
    Ok(())
}
