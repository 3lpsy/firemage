use super::{
    storage::{ProgressStore, ensure_private},
    types::Event,
};
use std::io;

#[cfg(test)]
pub(super) enum Fault {
    Append { sequence: usize, torn: bool },
    Flush { barrier: usize },
}

impl ProgressStore {
    #[cfg(test)]
    pub fn append(&mut self, event: Event) -> io::Result<()> {
        self.append_pending(event)?;
        self.flush()
    }
    /// A failed append poisons this writer; only a validated disk prefix may settle afterwards.
    pub fn append_pending(&mut self, event: Event) -> io::Result<()> {
        let cap = self.log_cap();
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| io::Error::other("mount progress plan missing"))?;
        if active.poisoned {
            return Err(io::Error::other("mount progress writer is poisoned"));
        }
        let mut cursor = active.cursor.clone();
        let mut record = super::log::encode(&event)?;
        cursor.accept(&event, record.len(), &active.plan, &active.groups)?;
        #[cfg(test)]
        if let Some(Fault::Append { sequence, torn }) = &active.fault
            && *sequence == active.events.len() + 1
        {
            if *torn {
                use std::io::Write;
                active.log.write_all(&[0, 0, 0, 8, 0])?;
            }
            active.poisoned = true;
            return Err(io::Error::other("injected progress append failure"));
        }
        let result = super::log::append(
            &mut active.log,
            active.events.len() as u64 + 1,
            &mut record,
            active.bytes,
            cap,
            self.limits.max_frame_bytes,
        );
        match result {
            Ok(bytes) => {
                active.bytes = bytes;
                active.events.push(event);
                active.cursor = cursor;
                Ok(())
            }
            Err(error) => {
                active.poisoned = true;
                Err(error)
            }
        }
    }
    pub fn flush(&mut self) -> io::Result<()> {
        let cap = self.log_cap();
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        if active.poisoned {
            return Err(io::Error::other("mount progress writer is poisoned"));
        }
        if active.durable == active.events.len() {
            return Ok(());
        }
        let result = (|| {
            #[cfg(test)]
            if let Some(Fault::Flush { barrier }) = &active.fault
                && *barrier == active.barriers + 1
            {
                return Err(io::Error::other("injected progress flush failure"));
            }
            if ensure_private(&active.log, cap)?.len() != active.bytes {
                return Err(io::Error::other("mount progress log changed"));
            }
            active.log.sync_all()
        })();
        match result {
            Ok(()) => {
                #[cfg(feature = "benchmark-faults")]
                if active.events[active.durable..]
                    .iter()
                    .any(|event| matches!(event, Event::Accepted { .. }))
                {
                    crate::benchmark::checkpoint("accepted-progress-durable", None);
                }
                active.durable = active.events.len();
                #[cfg(test)]
                {
                    active.barriers += 1;
                }
                Ok(())
            }
            Err(error) => {
                active.poisoned = true;
                active.failed_flush = true;
                Err(error)
            }
        }
    }
    /// Failed durability never publishes memory-only outcomes. An append failure reloads its actual prefix.
    pub fn prepare_settlement(&mut self) -> io::Result<()> {
        let cap = self.log_cap();
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        if active.failed_flush {
            return Err(io::Error::other(
                "mount progress durability failed; reopen required",
            ));
        }
        if active.poisoned {
            ensure_private(&active.log, cap)?;
            if let Err(error) = active.log.sync_all() {
                active.failed_flush = true;
                return Err(error);
            }
            let (events, bytes, cursor) = super::log::load(
                &self.root.join("active.log"),
                cap,
                self.limits.max_frame_bytes,
                &active.plan,
                &active.groups,
            )?;
            active.durable = events.len();
            active.events = events;
            active.bytes = bytes;
            active.cursor = cursor;
            Ok(())
        } else {
            self.flush()
        }
    }
}
