use super::{Event, Mutation};
use crate::{Coordinator, Endpoint, EndpointErrorKind, endpoint_error_kind};
use firemage_mount_types::EntryKind;
use std::{
    collections::BTreeSet,
    io::{self, Read},
};
impl Coordinator {
    pub(super) fn apply_effect(
        &mut self,
        endpoint: &mut dyn Endpoint,
        operation: &Mutation,
        index: usize,
        kept: &mut BTreeSet<(u8, firemage_mount_types::RelativePath)>,
        expected_tree: &firemage_mount_types::Manifest,
    ) -> io::Result<Event> {
        if kept.contains(&(operation.side as u8, operation.path.clone())) {
            return Ok(Event::Skipped { index });
        }
        let applied = if let Some(desired) = &operation.desired {
            let mut input: Box<dyn Read> = match desired.kind {
                EntryKind::File { size, digest } => self.open_content(digest, size)?,
                _ => Box::new(io::empty()),
            };
            let is_transport = !endpoint.is_local();
            let applied = endpoint.apply(
                &operation.path,
                operation.expected.as_ref(),
                desired,
                &mut self.rate.reader(&mut input).with_throttle(is_transport),
            )?;
            applied
                .ensure_valid(&operation.path, self.limits.max_file_bytes)
                .map_err(io::Error::other)?;
            if applied.kind != desired.kind
                || applied.hardlink != desired.hardlink
                || applied
                    .xattrs
                    .iter()
                    .any(|(name, value)| desired.xattrs.get(name) != Some(value))
            {
                return Err(io::Error::other(
                    "mount apply acknowledgment changed content",
                ));
            }
            Some(applied)
        } else {
            let expected = operation
                .expected
                .as_ref()
                .ok_or_else(|| io::Error::other("mount removal expected entry missing"))?;
            match endpoint.remove(&operation.path, expected) {
                Ok(()) => {}
                Err(error)
                    if matches!(expected.kind, EntryKind::Directory)
                        && endpoint_error_kind(&error)
                            == Some(EndpointErrorKind::DirectoryNotEmpty) =>
                {
                    let scanned = endpoint.scan_with_work(false, &mut |work| {
                        self.operation.as_ref().map_or(Ok(()), |context| {
                            context.scoped("directory-proof").observe("scan", work)
                        })
                    })?;
                    crate::validation::validate(&scanned, &self.limits)?;
                    if scanned.len() != expected_tree.len()
                        || scanned.iter().any(|(path, entry)| {
                            expected_tree
                                .get(path)
                                .is_none_or(|expected| !entry.is_content_equal(expected))
                        })
                        || scanned
                            .get(&operation.path)
                            .is_none_or(|current| !current.is_content_equal(expected))
                        || scanned
                            .keys()
                            .any(|path| path.is_descendant_of(&operation.path))
                        || !(endpoint
                            .skipped()
                            .iter()
                            .any(|path| path.is_descendant_of(&operation.path))
                            || endpoint.retained_directories().iter().any(|path| {
                                path == &operation.path || path.is_descendant_of(&operation.path)
                            }))
                    {
                        return Err(crate::changed("directory gained a visible child"));
                    }
                    kept.insert((operation.side as u8, operation.path.clone()));
                    return Ok(Event::Skipped { index });
                }
                Err(error) => return Err(error),
            }
            None
        };
        Ok(Event::Accepted {
            index,
            entry: applied,
        })
    }
}
