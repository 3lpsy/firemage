use super::types::{ActivePlan, Event};
use firemage_mount_types::EntryKind;
use std::{collections::BTreeSet, io};

pub(super) const MAX_OPERATIONS: usize = 64;
pub(super) const MAX_BYTES: usize = 1024 * 1024;

/// Eligibility is derived once from the immutable plan, including every original hardlink group.
pub(super) struct Groups {
    eligible: Vec<bool>,
    reserved: Vec<usize>,
}
impl Groups {
    pub fn new(plan: &ActivePlan) -> io::Result<Self> {
        Self::build(plan, |_, _| Ok(()))
    }
    pub fn new_admitted(plan: &ActivePlan, frame: usize, cap: u64) -> io::Result<Self> {
        let mut projected = 0u64;
        let groups = Self::build(plan, |intent, accepted| {
            for length in [intent, accepted] {
                let length = length.saturating_add(256);
                if length > frame {
                    return Err(io::Error::other(
                        "mount progress record exceeds frame limit",
                    ));
                }
                projected = projected
                    .checked_add(length as u64 + 44)
                    .ok_or_else(|| io::Error::other("mount progress size overflow"))?;
            }
            Ok(())
        })?;
        if projected > cap {
            return Err(io::Error::other("mount progress log exceeds limit"));
        }
        Ok(groups)
    }
    fn build(
        plan: &ActivePlan,
        mut observe_sizes: impl FnMut(usize, usize) -> io::Result<()>,
    ) -> io::Result<Self> {
        let mut excluded = BTreeSet::new();
        for manifest in [
            &plan.source,
            &plan.guest,
            &plan.desired_source,
            &plan.desired_guest,
        ] {
            for (path, entry) in manifest {
                if let Some(leader) = &entry.hardlink {
                    excluded.insert(path.clone());
                    excluded.insert(leader.clone());
                }
            }
        }
        let directories = |manifest: &firemage_mount_types::Manifest| {
            manifest
                .iter()
                .filter(|(_, entry)| matches!(entry.kind, EntryKind::Directory))
                .map(|(path, _)| path.clone())
                .collect::<BTreeSet<_>>()
        };
        let mut source = directories(&plan.source);
        let mut guest = directories(&plan.guest);
        let mut eligible = Vec::with_capacity(plan.operations.len());
        let mut reserved = Vec::with_capacity(plan.operations.len());
        for (index, operation) in plan.operations.iter().enumerate() {
            let directories = match operation.side {
                crate::Side::Source => &mut source,
                crate::Side::Guest => &mut guest,
            };
            let parent_exists = operation
                .path
                .as_bytes()
                .iter()
                .rposition(|byte| *byte == b'/')
                .is_none_or(|end| directories.contains(&operation.path.as_bytes()[..end]));
            eligible.push(
                matches!(plan.version, 2 | 3)
                    && parent_exists
                    && !excluded.contains(&operation.path)
                    && operation.desired.as_ref().is_some_and(|entry| {
                        matches!(entry.kind, EntryKind::File { .. }) && entry.hardlink.is_none()
                    })
                    && operation.expected.as_ref().is_none_or(|entry| {
                        matches!(entry.kind, EntryKind::File { .. }) && entry.hardlink.is_none()
                    }),
            );
            let intent = encoded_length(&Event::Intent { index })?;
            let accepted = encoded_length(&Event::Accepted {
                index,
                entry: operation.desired.clone(),
            })?;
            observe_sizes(intent, accepted)?;
            // Groups reserve 256 bytes per pair; new-plan admission reserves 256 per record.
            reserved.push(intent.saturating_add(accepted).saturating_add(88 + 256));
            if operation
                .desired
                .as_ref()
                .is_some_and(|entry| matches!(entry.kind, EntryKind::Directory))
            {
                directories.insert(operation.path.clone());
            } else {
                directories.remove(&operation.path);
            }
        }
        Ok(Self { eligible, reserved })
    }
    pub fn can_extend(&self, plan: &ActivePlan, start: usize, index: usize) -> bool {
        if index >= plan.operations.len() || index - start >= MAX_OPERATIONS {
            return false;
        }
        if index == start {
            return true;
        }
        self.eligible[start..=index]
            .iter()
            .all(|eligible| *eligible)
            && self.reserved[start..=index].iter().sum::<usize>() <= MAX_BYTES
            && plan.operations[start..index].iter().all(|prior| {
                let path = &plan.operations[index].path;
                path != &prior.path
                    && !path.is_descendant_of(&prior.path)
                    && !prior.path.is_descendant_of(path)
            })
    }
    pub fn end(&self, plan: &ActivePlan, start: usize) -> usize {
        let mut end = start + 1;
        while self.can_extend(plan, start, end) {
            end += 1;
        }
        end
    }
}

struct EncodedLength(usize);
impl io::Write for EncodedLength {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len())
            .ok_or_else(|| io::Error::other("mount progress size overflow"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn encoded_length(event: &Event) -> io::Result<usize> {
    let mut length = EncodedLength(0);
    serde_json::to_writer(&mut length, event).map_err(io::Error::other)?;
    Ok(length.0)
}

/// The parser permits only ordered groups and an incomplete final group, never unmatched ACKs.
#[derive(Clone, Default)]
pub(super) struct Cursor {
    start: usize,
    intents: usize,
    outcomes: usize,
    bytes: usize,
}
impl Cursor {
    pub fn accept(
        &mut self,
        event: &Event,
        bytes: usize,
        plan: &ActivePlan,
        groups: &Groups,
    ) -> io::Result<()> {
        if self.intents > 0 && self.outcomes == self.intents {
            self.start += self.intents;
            self.intents = 0;
            self.outcomes = 0;
            self.bytes = 0;
        }
        let valid = match event {
            Event::Intent { index } => {
                *index == self.start + self.intents
                    && self.outcomes == 0
                    && groups.can_extend(plan, self.start, *index)
            }
            Event::Accepted { index, .. } | Event::Skipped { index } => {
                self.outcomes < self.intents && *index == self.start + self.outcomes
            }
        };
        // A single legacy/large record stays bounded by the existing frame limit.
        if !valid || (self.intents > 1 && self.bytes.saturating_add(bytes) > MAX_BYTES) {
            return Err(io::Error::other("invalid mount progress group"));
        }
        self.bytes = self.bytes.saturating_add(bytes);
        match event {
            Event::Intent { .. } => self.intents += 1,
            _ => self.outcomes += 1,
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/length_tests.rs"]
mod tests;
