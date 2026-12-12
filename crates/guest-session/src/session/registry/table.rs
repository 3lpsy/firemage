use super::{
    attachment::Attachment, main::MainSlot, session::Session, start, tombstone::Tombstone,
};
use crate::session::{limits::Limits, overlay::Overlay};
use firemage_guest_protocol::{NO_SUCH_SESSION, RESERVED_SESSION, ServerMessage, SessionInfo};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool},
};

/// Every session in the helper, shared by all connection threads. Ephemeral sessions are only
/// counted, so their keys can never collide with a name.
pub struct Registry {
    pub limits: Limits,
    pub overlay: Arc<Overlay>,
    pub(super) enabled: AtomicBool,
    entries: Mutex<Entries>,
}

#[derive(Default)]
pub(super) struct Entries {
    pub(super) named: HashMap<String, Entry>,
    pub(super) ephemeral: usize,
    pub(super) main: MainSlot,
}

pub(super) enum Entry {
    /// Holds the slot and the name while the owner thread starts the process.
    Starting,
    Running(Arc<Session>),
    Exited(Arc<Tombstone>),
}

/// What a named `Attach` asks for; `command`, `user` and `cwd` apply only when it creates.
pub struct NamedRequest {
    pub name: String,
    pub command: Vec<String>,
    pub user: Option<String>,
    pub cwd: Option<String>,
}

/// An ephemeral session's slot, released on drop.
pub struct EphemeralSlot(Arc<Registry>);

impl Drop for EphemeralSlot {
    fn drop(&mut self) {
        self.0.lock().ephemeral -= 1;
    }
}

impl Registry {
    pub fn new(limits: Limits) -> Arc<Self> {
        Self::with_overlay(limits, Arc::default())
    }

    /// A registry whose new sessions apply the host-pushed hardware `overlay`.
    pub fn with_overlay(limits: Limits, overlay: Arc<Overlay>) -> Arc<Self> {
        Arc::new(Self {
            limits,
            overlay,
            enabled: AtomicBool::new(true),
            entries: Mutex::default(),
        })
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        let entries = self.lock();
        let mut sessions: Vec<_> = entries
            .named
            .values()
            .filter_map(|entry| match entry {
                Entry::Starting => None,
                Entry::Running(session) => Some(session.info(None)),
                Entry::Exited(tombstone) => Some(tombstone.info.clone()),
            })
            .chain(Self::main_info(&entries.main))
            .collect();
        sessions.sort_by(|a, b| a.name.cmp(&b.name));
        sessions
    }

    /// Hangs up a running session (its slot is kept until the owner reaps it) or drops a tombstone.
    pub fn kill(&self, name: &str) -> io::Result<()> {
        if name == RESERVED_SESSION {
            return Err(io::Error::other(
                "use vm stop or vm shutdown to end the main workload",
            ));
        }
        let mut entries = self.lock();
        match entries.named.get(name) {
            Some(Entry::Running(session)) => session.request_kill(),
            Some(Entry::Exited(_)) => drop(entries.named.remove(name)),
            Some(Entry::Starting) => {
                return Err(io::Error::other("session is starting; try again"));
            }
            None => return Err(io::Error::new(io::ErrorKind::NotFound, NO_SUCH_SESSION)),
        }
        Ok(())
    }

    pub fn reserve_ephemeral(self: &Arc<Self>) -> io::Result<EphemeralSlot> {
        let mut entries = self.lock();
        self.ensure_enabled()?;
        self.ensure_capacity(&mut entries)?;
        entries.ephemeral += 1;
        Ok(EphemeralSlot(self.clone()))
    }

    /// Hands `attachment` to a running session, replays a tombstone, or creates the session on
    /// a new owner thread. A refusal returns the attachment when it is still unused.
    pub fn attach(
        self: &Arc<Self>,
        request: NamedRequest,
        mut attachment: Attachment,
    ) -> Result<(), (io::Error, Option<Box<Attachment>>)> {
        if let Err(error) = self.ensure_enabled() {
            return Err((error, Some(Box::new(attachment))));
        }
        if request.name == RESERVED_SESSION {
            return self.attach_main(attachment);
        }
        let mut entries = self.lock();
        if let Err(error) = self.ensure_enabled() {
            return Err((error, Some(Box::new(attachment))));
        }
        let name = request.name.clone();
        let greeting = |created| ServerMessage::Attached {
            session: Some(name.clone()),
            created,
        };
        match entries.named.get(&request.name) {
            Some(Entry::Running(session)) => {
                attachment.greeting = greeting(false);
                session.hand_over(attachment);
                return Ok(());
            }
            Some(Entry::Starting) => {
                let error = io::Error::other("session is starting; try again");
                return Err((error, Some(Box::new(attachment))));
            }
            Some(Entry::Exited(_)) => {
                let Some(Entry::Exited(tombstone)) = entries.named.remove(&request.name) else {
                    unreachable!("entry was just matched");
                };
                drop(entries);
                attachment.greeting = greeting(false);
                return tombstone
                    .replay(attachment, self.limits.scrollback)
                    .map_err(|error| (error, None));
            }
            None => {}
        }
        if let Err(error) = self.ensure_capacity(&mut entries) {
            return Err((error, Some(Box::new(attachment))));
        }
        entries.named.insert(request.name.clone(), Entry::Starting);
        drop(entries);
        attachment.greeting = greeting(true);
        let registry = self.clone();
        // A failed spawn drops the closure, so the attachment waits here to get the error.
        let handoff = Arc::new(Mutex::new(Some(attachment)));
        let taken = handoff.clone();
        // The owner thread spawns the process: PR_SET_PDEATHSIG follows the spawning thread.
        std::thread::Builder::new()
            .name("web-shell-session".into())
            .spawn(move || {
                if let Some(attachment) = take(&taken) {
                    start::start_named(registry, request, attachment);
                }
            })
            .map(drop)
            .map_err(|error| {
                self.release(&name, None);
                (error, take(&handoff).map(Box::new))
            })
    }

    // Tombstones count as sessions; the oldest makes room, running sessions never do.
    fn ensure_capacity(&self, entries: &mut Entries) -> io::Result<()> {
        if entries.named.len() + entries.ephemeral < self.limits.max_sessions {
            return Ok(());
        }
        let oldest = entries
            .named
            .iter()
            .filter_map(|(name, entry)| match entry {
                Entry::Exited(tombstone) => Some((tombstone.since, name.clone())),
                _ => None,
            })
            .min();
        let Some((_, name)) = oldest else {
            return Err(io::Error::other(format!(
                "this VM already has {} terminal sessions ({} named, {} open shells); close a shell \
                 or end a named session with `firemage vm session kill`",
                self.limits.max_sessions,
                entries.named.len(),
                entries.ephemeral
            )));
        };
        entries.named.remove(&name);
        Ok(())
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Entries> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

fn take(handoff: &Mutex<Option<Attachment>>) -> Option<Attachment> {
    handoff
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take()
}
