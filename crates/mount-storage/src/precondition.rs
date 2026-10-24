use crate::{S3Storage, observe::implicit_directory};
use firemage_mount_types::{Entry, EntryKind, RelativePath};

impl S3Storage {
    pub(crate) async fn precondition(
        &self,
        path: &RelativePath,
        expected: Option<&Entry>,
    ) -> anyhow::Result<Option<String>> {
        let key = self.grant.key(path)?;
        let file = self.observe_object(&key, path).await?;
        let directory = self.observe_object(&format!("{key}/"), path).await?;
        anyhow::ensure!(
            file.is_none() || directory.is_none(),
            "conflicting object file and directory keys"
        );
        let actual = file.or(directory);
        let (actual, version) = match actual {
            Some((mut entry, version)) => {
                if let Some(leader) = &entry.hardlink {
                    let other = self
                        .observe_object(&self.grant.key(leader)?, leader)
                        .await?;
                    if other.is_none_or(|(other, _)| {
                        other.hardlink.is_some()
                            || other.kind != entry.kind
                            || other.mode != entry.mode
                            || other.xattrs != entry.xattrs
                    }) {
                        entry.hardlink = None;
                    }
                }
                (Some(entry), Some(version))
            }
            None if self.has_descendants(path).await? => (Some(implicit_directory()), None),
            None => (None, None),
        };
        match (expected, actual) {
            (None, None) => (),
            (Some(expected), Some(actual)) if actual.is_content_equal(expected) => (),
            // An implicit directory disappears when its last child is removed.
            (Some(expected), None) if matches!(expected.kind, EntryKind::Directory) => (),
            _ => anyhow::bail!("object changed since baseline"),
        }
        Ok(version)
    }
}
