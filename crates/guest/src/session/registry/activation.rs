use super::table::{Entry, Registry};
use std::{io, sync::atomic::Ordering};

impl Registry {
    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }
    pub(crate) fn ensure_enabled(&self) -> io::Result<()> {
        if !self.is_enabled() {
            return Err(io::Error::other("terminal is disabled"));
        }
        Ok(())
    }
    pub(crate) fn disable(&self) -> io::Result<()> {
        if self.limits.main.is_some() {
            return Err(io::Error::other("main terminal requires the service"));
        }
        self.enabled.store(false, Ordering::Release);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
        loop {
            let mut entries = self.lock();
            entries
                .named
                .retain(|_, entry| !matches!(entry, Entry::Exited(_)));
            if entries.named.is_empty() && entries.ephemeral == 0 {
                return Ok(());
            }
            for entry in entries.named.values() {
                if let Entry::Running(session) = entry {
                    session.request_kill();
                }
            }
            drop(entries);
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::other("terminal sessions are still stopping"));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
