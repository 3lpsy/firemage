use super::{
    registry::Binding,
    root_permissions::{Metadata, Operations},
    topology::{Topology, is_same_directory},
};
use firemage_guest_control_protocol::Binding as Definition;
use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

type Bindings = BTreeMap<String, Arc<Binding>>;

pub(super) fn replace(
    current: &mut Bindings,
    definitions: Vec<Definition>,
    operations: &mut impl Operations,
    views: Option<&super::read_only::Views>,
) -> io::Result<()> {
    let topology = Topology::read_with_views(views)?;
    let mut next = BTreeMap::new();
    let mut changed = Vec::new();
    for definition in definitions {
        let id = definition.config.attachment.mount_id.clone();
        let old = current.get(&id);
        let same_generation = old.is_some_and(|old| old.generation == definition.generation);
        if same_generation {
            let old = old.unwrap();
            if old.definition.attachment != definition.config.attachment
                || old.definition.limits != definition.config.limits
            {
                return Err(io::Error::other("mount binding generation was reused"));
            }
            if old.definition.filter() == definition.config.filter()
                && old.active.load(Ordering::Acquire)
            {
                topology.ensure_supported(&old.directory)?;
                next.insert(id, old.clone());
                continue;
            }
        }
        // A fenced root is repaired through its retained descriptor, never a replacement pathname.
        let directory = if same_generation {
            let directory = old.unwrap().directory.try_clone()?;
            topology.ensure_supported(&directory)?;
            directory
        } else if let Some(directory) = views.map(|views| views.root(&id)).transpose()?.flatten() {
            topology.ensure_supported(&directory)?;
            directory
        } else {
            topology
                .open(&definition.config.attachment.guest_path)
                .map_err(|error| attachment_error(&id, error))?
        };
        let binding = Arc::new(Binding {
            definition: definition.config,
            generation: definition.generation,
            directory,
            epoch: AtomicU64::new(0),
            active: AtomicBool::new(true),
            gate: Mutex::new(()),
            failure: Mutex::new(None),
            flush: Default::default(),
        });
        // Ignore validation is read-only; allocate identities after every destination passed preflight.
        binding
            .endpoint_without_identity()
            .map_err(|error| attachment_error(&id, error))?;
        changed.push(binding.clone());
        next.insert(id, binding);
    }
    let directories: Vec<_> = next.values().map(|binding| &binding.directory).collect();
    topology.ensure_unchanged(&directories)?;
    for binding in &changed {
        binding
            .endpoint()
            .map_err(|error| attachment_error(&binding.definition.attachment.mount_id, error))?;
    }
    // Hold all existing gates in ID order so root snapshots follow every in-flight operation.
    let previous: Vec<_> = current.values().cloned().collect();
    let _gates = previous
        .iter()
        .map(|binding| {
            binding
                .gate
                .lock()
                .map_err(|_| io::Error::other("mount binding lock failed"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    topology.ensure_unchanged(&directories)?;
    let originals = changed
        .iter()
        .map(|binding| Metadata::read(&binding.directory))
        .collect::<io::Result<Vec<_>>>()?;
    for (index, binding) in changed.iter().enumerate() {
        if let Err(error) = operations.apply(
            &binding.directory,
            &binding.definition.attachment.permissions,
        ) {
            let mut failures = Vec::new();
            for (touched, original) in changed[..=index].iter().zip(&originals).rev() {
                if let Err(rollback) = operations.restore(&touched.directory, *original) {
                    let failure = format!(
                        "mount {} root permission rollback failed: {rollback}",
                        touched.definition.attachment.mount_id
                    )
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(256)
                    .collect::<String>();
                    for old in current.values() {
                        if is_same_directory(&touched.directory, &old.directory).unwrap_or(true) {
                            old.active.store(false, Ordering::Release);
                            *old.failure
                                .lock()
                                .unwrap_or_else(|error| error.into_inner()) = Some(failure.clone());
                        }
                    }
                    failures.push(failure);
                }
            }
            let mut message =
                attachment_error(&binding.definition.attachment.mount_id, error).to_string();
            if !failures.is_empty() {
                message.push_str("; ");
                message.push_str(&failures.join("; "));
            }
            return Err(io::Error::other(message));
        }
    }
    for (id, binding) in current.iter() {
        if !next.get(id).is_some_and(|new| Arc::ptr_eq(new, binding)) {
            binding.active.store(false, Ordering::Release);
        }
    }
    *current = next;
    Ok(())
}

fn attachment_error(id: &str, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("mount {id} root preparation: {error}"),
    )
}
