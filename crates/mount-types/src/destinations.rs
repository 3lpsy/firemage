use crate::AttachmentDefinition;
use std::path::Path;

pub const RESERVED_GUEST_DIRECTORIES: [&str; 6] =
    ["/firemage", "/proc", "/sys", "/dev", "/run", "/boot"];

/// Validates the complete set before any guest directory is opened or changed.
pub fn ensure_guest_destinations<'a>(
    attachments: impl IntoIterator<Item = &'a AttachmentDefinition>,
) -> Result<(), String> {
    let mut previous: Vec<&AttachmentDefinition> = Vec::new();
    for attachment in attachments {
        attachment.ensure_valid()?;
        let path = Path::new(&attachment.guest_path);
        if RESERVED_GUEST_DIRECTORIES
            .iter()
            .any(|root| path.starts_with(root) || Path::new(root).starts_with(path))
        {
            return Err("mount destination overlaps a reserved guest directory".into());
        }
        if previous.iter().any(|other| {
            let other_path = Path::new(&other.guest_path);
            other.mount_id == attachment.mount_id
                || path.starts_with(other_path)
                || other_path.starts_with(path)
        }) {
            return Err("duplicate mount or overlapping guest mount destinations".into());
        }
        previous.push(attachment);
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/destinations_tests.rs"]
mod tests;
