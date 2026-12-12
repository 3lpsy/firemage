use super::types::*;
use crate::validation::validate;
use firemage_mount_types::Limits;
use std::io;
pub(super) fn validate_plan(plan: &ActivePlan, limits: &Limits) -> io::Result<()> {
    if !matches!(plan.version, 1..=3)
        || plan.attachment.is_empty()
        || plan.attachment.len() > 128
        || !identities(&plan.source_identity, &plan.guest_identity)
        || plan.prior_revision.checked_add(1) != Some(plan.revision)
        || plan.decisions.len() > limits.max_entries.saturating_mul(2)
        || plan.operations.len() > limits.max_entries.saturating_mul(8).saturating_add(8)
    {
        return Err(io::Error::other("invalid mount active plan"));
    }
    for manifest in [
        &plan.source,
        &plan.guest,
        &plan.desired_source,
        &plan.desired_guest,
    ] {
        validate(manifest, limits)?;
    }
    if let Some(base) = &plan.baseline {
        validate(&base.source, limits)?;
        validate(&base.guest, limits)?;
    }
    for decision in &plan.decisions {
        if let Some(entry) = &decision.entry {
            entry
                .ensure_valid(&decision.path, limits.max_file_bytes)
                .map_err(io::Error::other)?;
        }
    }
    // Legacy operation preconditions were planned with filesystem effects, even for S3.
    let mut source = super::tree::MutationTree::with_topology(
        plan.source.clone(),
        plan.source_topology.unwrap_or_default(),
    );
    let mut guest = super::tree::MutationTree::new(plan.guest.clone());
    for operation in &plan.operations {
        validate_mutation(operation, limits)?;
        let current = match operation.side {
            crate::Side::Source => &mut source,
            crate::Side::Guest => &mut guest,
        };
        if current.manifest.get(&operation.path) != operation.expected.as_ref() {
            return Err(io::Error::other(
                "mount intent expected entry differs from prior effects",
            ));
        }
        if let Some(supplier) = &operation.supplier {
            let original = match supplier.side {
                crate::Side::Source => &plan.source,
                crate::Side::Guest => &plan.guest,
            };
            if original.get(&supplier.path) != supplier.entry.as_ref() {
                return Err(io::Error::other(
                    "mount supplier differs from the original observation",
                ));
            }
        }
        current.apply(&operation.path, operation.desired.clone())?;
    }
    if plan.version == 3 && crate::pipeline::Schedule::new(plan)?.is_none() {
        return Err(io::Error::other(
            "mount pipelined plan has capture dependencies",
        ));
    }
    Ok(())
}
pub(super) fn validate_owner(owner: &OwnerProgress, limits: &Limits) -> io::Result<()> {
    if owner.attachment.is_empty()
        || owner.attachment.len() > 128
        || !identities(&owner.source_identity, &owner.guest_identity)
        || owner.source.len().saturating_add(owner.guest.len())
            > limits.max_entries.saturating_mul(4)
        || owner.pins.len() > limits.max_entries.saturating_mul(4)
        || owner.uncertain_batch.len() > super::group::MAX_OPERATIONS
        || (owner.uncertain.is_some() && !owner.uncertain_batch.is_empty())
    {
        return Err(io::Error::other("invalid mount progress owner"));
    }
    let mut unresolved = std::collections::BTreeSet::new();
    for operation in owner.uncertain.iter().chain(&owner.uncertain_batch) {
        validate_mutation(operation, limits)?;
        if !unresolved.insert((operation.side as u8, &operation.path)) {
            return Err(io::Error::other("duplicate uncertain mount effect"));
        }
    }
    for (path, entry) in owner.source.iter().chain(&owner.guest) {
        if let Some(entry) = entry {
            entry
                .ensure_valid(path, limits.max_file_bytes)
                .map_err(io::Error::other)?;
        }
    }
    Ok(())
}

fn identities(source: &Option<String>, guest: &Option<String>) -> bool {
    source
        .iter()
        .chain(guest)
        .all(|identity| firemage_mount_types::is_tree_identity(identity))
}
fn validate_mutation(operation: &Mutation, limits: &Limits) -> io::Result<()> {
    if operation.expected.is_none() && operation.desired.is_none() {
        return Err(io::Error::other("mount intent has no effect"));
    }
    for entry in operation.expected.iter().chain(operation.desired.iter()) {
        entry
            .ensure_valid(&operation.path, limits.max_file_bytes)
            .map_err(io::Error::other)?;
    }
    if let Some(supplier) = &operation.supplier
        && let Some(entry) = &supplier.entry
    {
        entry
            .ensure_valid(&supplier.path, limits.max_file_bytes)
            .map_err(io::Error::other)?;
    }
    Ok(())
}
