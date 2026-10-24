use crate::Coordinator;
use std::io;

impl Coordinator {
    /// Only an unchanged, fenced binding may renew its generation without losing comparisons.
    pub fn renew_binding_generation(
        &mut self,
        id: &str,
        previous: u64,
        generation: u64,
    ) -> io::Result<()> {
        if id.is_empty() || id.len() > 128 || previous.checked_add(1) != Some(generation) {
            return Err(io::Error::other("invalid mount generation renewal"));
        }
        if let Some(context) = &self.operation {
            context.checkpoint()?;
        }
        self.settle_progress()?;
        let baseline = self.baselines.get(id)?;
        let owner = self.progress.owners.get(id).cloned();
        if self
            .generations
            .get(id)
            .is_some_and(|value| *value > generation)
            || baseline
                .as_ref()
                .is_some_and(|base| base.binding_generation > generation)
            || owner
                .as_ref()
                .is_some_and(|owner| owner.generation > generation)
        {
            return Err(io::Error::other(
                "mount renewal comparison identity changed",
            ));
        }
        // A failed config edit may leave older facts; normal first-attachment rules ignore them.
        let baseline = baseline.filter(|base| base.binding_generation >= previous);
        let owner = owner.filter(|owner| owner.generation >= previous);
        if owner
            .as_ref()
            .is_some_and(|owner| owner.source_identity != self.journal.source_identity)
            || baseline
                .as_ref()
                .zip(owner.as_ref())
                .is_some_and(|(base, owner)| base.guest_identity != owner.guest_identity)
        {
            return Err(io::Error::other(
                "mount renewal comparison identity changed",
            ));
        }
        // Each durable record accepts either generation so a crash between writes is replayable.
        if let Some(mut owner) = owner {
            owner.generation = generation;
            self.progress.put_owner(owner)?;
        }
        if let Some(mut baseline) = baseline {
            baseline.binding_generation = generation;
            self.baselines.put(id, baseline)?;
        }
        self.clear_staging_pins(id)?;
        self.generations.insert(id.into(), generation);
        self.collect_objects()
    }
}

#[cfg(test)]
#[path = "tests/renewal_tests.rs"]
mod tests;
