use super::*;
use crate::{Coordinator, Side};
use firemage_mount_types::EntryKind;
use std::io;

impl Coordinator {
    /// Persist owner comparisons before publishing shared source facts; neither claims a full scan.
    pub(crate) fn settle_progress(&mut self) -> io::Result<()> {
        self.progress.prepare_settlement()?;
        let Some(active) = &self.progress.active else {
            return Ok(());
        };
        let plan = &active.plan;
        let marker = Marker {
            digest: active.digest,
            sequence: active.events.len() as u64,
            revision: plan.revision,
        };
        let mut owner = self
            .progress
            .owners
            .get(&plan.attachment)
            .filter(|owner| {
                owner.source_identity == plan.source_identity
                    && owner.guest_identity == plan.guest_identity
                    && owner.generation == plan.generation
            })
            .cloned()
            .unwrap_or(OwnerProgress {
                attachment: plan.attachment.clone(),
                source_identity: plan.source_identity.clone(),
                guest_identity: plan.guest_identity.clone(),
                generation: plan.generation,
                marker: marker.clone(),
                source: Default::default(),
                guest: Default::default(),
                pins: Default::default(),
                uncertain: None,
                uncertain_batch: Vec::new(),
                legacy_guest: false,
            });
        if owner.marker.digest == marker.digest && owner.marker.sequence > marker.sequence {
            return Err(io::Error::other("mount progress sequence regressed"));
        }
        // Resolve legacy effects without changing the encoded plan or its digest/log ownership.
        let legacy_source =
            plan.source_topology.is_none() && plan.source_identity == self.journal.source_identity;
        let topology = plan.source_topology.unwrap_or_else(|| {
            if legacy_source {
                self.source_topology
            } else {
                Default::default()
            }
        });
        let mut source = super::tree::MutationTree::with_topology(plan.source.clone(), topology);
        let mut guest = super::tree::MutationTree::new(plan.guest.clone());
        let mut accepted_source = Vec::new();
        let mut accepted_guest = Vec::new();
        for event in &active.events {
            match event {
                Event::Skipped { index } => owner
                    .uncertain_batch
                    .retain(|operation| operation != &plan.operations[*index]),
                Event::Intent { index } => {
                    let operation = &plan.operations[*index];
                    if !owner.uncertain_batch.contains(operation) {
                        owner.uncertain_batch.push(operation.clone());
                    }
                }
                Event::Accepted { index, entry } => {
                    let operation = &plan.operations[*index];
                    if let Some(entry) = entry {
                        entry
                            .ensure_valid(&operation.path, self.limits.max_file_bytes)
                            .map_err(io::Error::other)?;
                    }
                    if operation
                        .desired
                        .as_ref()
                        .map(|desired| (&desired.kind, &desired.hardlink))
                        != entry.as_ref().map(|entry| (&entry.kind, &entry.hardlink))
                    {
                        return Err(io::Error::other("invalid durable mount acknowledgment"));
                    }
                    let tree = match operation.side {
                        Side::Source => &mut source,
                        Side::Guest => &mut guest,
                    };
                    tree.apply(&operation.path, entry.clone())?;
                    match operation.side {
                        Side::Source => accepted_source.push(operation),
                        Side::Guest => accepted_guest.push(operation),
                    }
                    if let Some(supplier) = &operation.supplier {
                        match supplier.side {
                            Side::Source => &mut owner.source,
                            Side::Guest => &mut owner.guest,
                        }
                        .insert(supplier.path.clone(), supplier.entry.clone());
                    }
                    owner.uncertain_batch.retain(|pending| pending != operation);
                }
            }
        }
        owner
            .source
            .extend(operations::differences(&plan.source, &source.manifest));
        owner
            .guest
            .extend(operations::differences(&plan.guest, &guest.manifest));
        owner.pins.clear();
        for entry in owner
            .source
            .values()
            .chain(owner.guest.values())
            .filter(|_| plan.version != 3)
            .filter_map(|entry| entry.as_ref())
            .chain(owner.uncertain_batch.iter().flat_map(|operation| {
                operation
                    .expected
                    .iter()
                    .chain(operation.desired.iter())
                    .chain(
                        operation
                            .supplier
                            .iter()
                            .flat_map(|supplier| supplier.entry.iter()),
                    )
            }))
        {
            if let EntryKind::File { digest, .. } = entry.kind {
                owner.pins.insert(digest);
            }
        }
        owner.marker = marker.clone();
        let id = plan.attachment.clone();
        let source_identity = plan.source_identity.clone();
        let origins: Vec<_> = accepted_source
            .iter()
            .map(|operation| {
                (
                    operation.path.clone(),
                    operation.supplier.as_ref().map(|supplier| supplier.side),
                )
            })
            .collect();
        let any_accepted = !accepted_source.is_empty() || !accepted_guest.is_empty();
        self.progress.put_owner(owner)?;
        if self.journal.settled.get(&id) != Some(&marker)
            || (legacy_source && topology == crate::SourceTopology::Objects)
        {
            if self.journal.source_identity == source_identity {
                self.journal.source_head = source.manifest;
                for (path, supplier) in origins {
                    if supplier == Some(Side::Guest) {
                        self.journal.origins.insert(path, id.clone());
                    } else {
                        self.journal.origins.remove(&path);
                    }
                }
            }
            if any_accepted {
                self.journal.revision = self.journal.revision.max(marker.revision);
            }
            if self
                .journal
                .pending
                .as_ref()
                .is_some_and(|pending| pending.progress_digest == Some(marker.digest))
            {
                self.journal.pending = None;
            }
            self.journal.settled.insert(id, marker);
            self.persist()?;
        }
        self.progress.clear()
    }
}
