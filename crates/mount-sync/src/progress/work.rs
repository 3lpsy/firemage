use super::types::Mutation;
use crate::{Coordinator, ObservedWork};
use sha2::{Digest, Sha256};
use std::io;

impl Coordinator {
    /// The exact plan reserves apply work and both durable records before slow metadata I/O starts.
    pub(crate) fn observe_mutation_work(&self, operations: &[Mutation]) -> io::Result<()> {
        let Some(context) = &self.operation else {
            return Ok(());
        };
        for mutation in operations {
            let context = context.scoped(if mutation.side == crate::Side::Source {
                "source"
            } else {
                "guest"
            });
            if let Some(desired) = &mutation.desired {
                // Protocol streaming observes the same key, so admission never double-credits bytes.
                context.observe_entry("apply", &mutation.path, desired)?;
            } else {
                let digest = hex::encode(Sha256::digest(mutation.path.as_bytes()));
                context.observe(
                    &format!("remove:{digest}"),
                    ObservedWork {
                        entries: 1,
                        bytes: 0,
                    },
                )?;
            }
        }
        for (index, chunk) in operations.chunks(self.limits.max_entries).enumerate() {
            for phase in ["intent", "acceptance"] {
                context.observe(
                    &format!("planned-{phase}-{index}"),
                    ObservedWork {
                        entries: chunk.len() as u64,
                        bytes: 0,
                    },
                )?;
            }
        }
        Ok(())
    }
}
