use super::{
    attachment::Attachment,
    leader::{Leader, MainLink},
    owner::Owner,
    session::Session,
    start::MIN_RING,
    table::Registry,
    tee::Tee,
    tombstone::Tombstone,
};
use firemage_guest_protocol::{RESERVED_SESSION, ServerMessage, SessionInfo};
use std::{fs::File, io, sync::Arc, time::Instant};

/// The main workload's own slot, outside `max_sessions`: it is registered once per boot, never
/// killed or evicted, and its tombstone outlives every replay.
#[derive(Default)]
pub(super) enum MainSlot {
    #[default]
    Absent,
    Running(Arc<Session>),
    Exited(Arc<Tombstone>),
    /// The owner failed or `Registered` could not be sent; `--main` drains the PTY instead.
    Lost,
}

type Refusal = (io::Error, Option<Box<Attachment>>);

impl Registry {
    /// Serves the main workload's PTY on its own owner thread. Refused when `terminal.json`
    /// has no main section or a workload already registered this boot. `link` runs once the
    /// slot is claimed and before the owner starts; its error marks the slot lost.
    pub fn register_main(
        self: &Arc<Self>,
        program: &str,
        console: Option<File>,
        link: impl FnOnce() -> io::Result<MainLink>,
    ) -> io::Result<()> {
        if self.limits.main.is_none() {
            return Err(io::Error::other("this guest has no main workload terminal"));
        }
        let command = [program.to_owned()];
        let session = Session::new(RESERVED_SESSION.into(), &command, None, (24, 80))?;
        let session = Arc::new(session);
        {
            let mut entries = self.lock();
            if !matches!(entries.main, MainSlot::Absent) {
                return Err(io::Error::other("the main workload is already registered"));
            }
            entries.main = MainSlot::Running(session.clone());
        }
        let link = match link() {
            Ok(link) => link,
            Err(error) => {
                self.release_main(&session);
                return Err(error);
            }
        };
        let registry = self.clone();
        let capacity = self.limits.scrollback.max(MIN_RING);
        let owned = session.clone();
        let spawned = std::thread::Builder::new()
            .name("web-shell-main".into())
            .spawn(move || {
                let guard = LostOnPanic(registry.clone(), owned.clone());
                let mut owner = Owner::new(
                    registry,
                    Some(owned),
                    None,
                    Leader::Registered(link),
                    capacity,
                );
                owner.tee = console.map(|console| Tee::new(console, Instant::now()));
                if let Err(error) = owner.run() {
                    eprintln!("web-shell main session: {error}");
                }
                drop(guard);
            });
        if let Err(error) = spawned {
            self.release_main(&session);
            return Err(error);
        }
        Ok(())
    }

    /// Attaches to the running workload or replays its tombstone, which stays for later attaches.
    pub(super) fn attach_main(&self, mut attachment: Attachment) -> Result<(), Refusal> {
        attachment.greeting = ServerMessage::Attached {
            session: Some(RESERVED_SESSION.into()),
            created: false,
        };
        let found = match &self.lock().main {
            MainSlot::Running(session) => {
                session.hand_over(attachment);
                return Ok(());
            }
            MainSlot::Exited(tombstone) => Ok(tombstone.clone()),
            MainSlot::Absent if self.limits.main.is_none() => {
                Err("the main process has no terminal; this guest was started without workload.tty")
            }
            MainSlot::Absent => Err("the main process has not started yet"),
            MainSlot::Lost => Err(
                "the main process is no longer attachable after a guest helper error; its output continues on the serial console",
            ),
        };
        match found {
            // Replays without the registry lock; the tombstone stays for later attaches.
            Ok(tombstone) => tombstone
                .replay(attachment, self.limits.scrollback)
                .map_err(|error| (error, None)),
            Err(message) => Err((io::Error::other(message), Some(Box::new(attachment)))),
        }
    }

    pub(super) fn main_info(slot: &MainSlot) -> Option<SessionInfo> {
        match slot {
            MainSlot::Running(session) => Some(session.info(None)),
            MainSlot::Exited(tombstone) => Some(tombstone.info.clone()),
            MainSlot::Absent | MainSlot::Lost => None,
        }
    }

    /// Marks a failed main owner; `--main` sees the link close and drains the PTY itself.
    pub(super) fn release_main(&self, session: &Arc<Session>) {
        let mut entries = self.lock();
        if matches!(&entries.main, MainSlot::Running(running) if Arc::ptr_eq(running, session)) {
            entries.main = MainSlot::Lost;
        }
    }
}

struct LostOnPanic(Arc<Registry>, Arc<Session>);

impl Drop for LostOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.release_main(&self.1);
        }
    }
}
