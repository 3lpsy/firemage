use super::registry::{Binding, Registry};
use firemage_guest_control_protocol::Binding as Definition;
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

impl Registry {
    // Renew one unchanged root through its pinned descriptor; unrelated endpoints keep running.
    pub(crate) fn renew(
        &self,
        token: &str,
        id: &str,
        expected: u64,
        generation: u64,
    ) -> io::Result<()> {
        if expected == 0 || expected.checked_add(1) != Some(generation) {
            return Err(io::Error::other("invalid mount renewal generation"));
        }
        let run = self
            .run
            .get()
            .ok_or_else(|| io::Error::other("mount run unavailable"))?;
        let progress = self.progress.status()?;
        if progress.run_token.as_deref() != Some(token) {
            return Err(io::Error::other("mount run changed"));
        }
        let mut bindings = self
            .bindings
            .lock()
            .map_err(|_| io::Error::other("mount registry lock failed"))?;
        let old = bindings
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::other("unknown mount attachment"))?;
        if old.generation != expected && old.generation != generation {
            return Err(io::Error::other("mount renewal generation changed"));
        }
        if !old.active.load(Ordering::Acquire) {
            return Err(io::Error::other(
                "mount root is fenced; repair its configuration before retrying",
            ));
        }
        let _gate = old
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        let topology = super::topology::Topology::read_with_views(self.views.get())?;
        topology.ensure_unchanged(
            &bindings
                .values()
                .map(|binding| &binding.directory)
                .collect::<Vec<_>>(),
        )?;
        if old.generation == expected {
            let replacement = Arc::new(Binding {
                definition: old.definition.clone(),
                generation,
                directory: old.directory.try_clone()?,
                epoch: AtomicU64::new(0),
                active: AtomicBool::new(true),
                gate: Mutex::new(()),
                failure: Mutex::new(None),
                flush: Default::default(),
            });
            replacement.flush.adopt(token);
            old.active.store(false, Ordering::Release);
            bindings.insert(id.into(), replacement);
        }
        let current = bindings
            .values()
            .map(|binding| {
                (
                    Definition {
                        generation: binding.generation,
                        config: binding.definition.clone(),
                    },
                    binding.active.load(Ordering::Acquire),
                )
            })
            .collect::<Vec<_>>();
        run.renew_binding(&current)
    }
}
