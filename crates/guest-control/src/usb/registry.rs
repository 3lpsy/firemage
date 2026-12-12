use super::{
    driver::capacity,
    ports::{ATTACHED, FREE},
    state::{Entry, HANDOFF_TTL, State, diagnostic},
};
use firemage_guest_control_protocol::{
    MAX_USB_ATTACHMENTS, USB_VERSION, UsbAttachmentState, UsbDataHello, UsbPrepare, UsbStatus,
};
use std::{
    fs::File,
    io,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use uuid::Uuid;

pub(crate) struct Registry {
    pub(super) inner: Mutex<State>,
    pub(super) listening: AtomicBool,
}

impl Registry {
    pub(crate) fn new() -> Arc<Self> {
        let registry = Arc::new(Self {
            inner: Mutex::new(State::default()),
            listening: AtomicBool::new(false),
        });
        if let Err(error) = super::service::start(registry.clone()) {
            eprintln!("USB data listener unavailable: {}", diagnostic(error));
        }
        registry
    }

    #[cfg(test)]
    pub(crate) fn unavailable() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(State::default()),
            listening: AtomicBool::new(false),
        })
    }

    pub(super) fn lock(&self) -> io::Result<MutexGuard<'_, State>> {
        self.inner
            .lock()
            .map_err(|_| io::Error::other("USB registry lock failed"))
    }

    pub(crate) fn status(&self) -> UsbStatus {
        let mut status = UsbStatus {
            version: USB_VERSION,
            available: false,
            reason: None,
            max_devices: 0,
            attachments: vec![],
        };
        let result = (|| {
            let mut state = self.lock()?;
            let ports = state.ports();
            status.attachments = state.entries.values().map(Entry::status).collect();
            status.max_devices = if status.attachments.is_empty() {
                0
            } else {
                MAX_USB_ATTACHMENTS as u32
            };
            status.max_devices = capacity(&ports?) as u32;
            if !self.listening.load(Ordering::Acquire) {
                return Err(io::Error::other("USB data listener is unavailable"));
            }
            status.available = true;
            Ok(())
        })();
        if let Err(error) = result {
            status.reason = Some(diagnostic(error));
        }
        status
    }

    // Reserve a kernel-compatible port before the host changes ownership of its physical device.
    pub(crate) fn prepare(&self, request: UsbPrepare) -> io::Result<()> {
        request.ensure_valid()?;
        if !self.listening.load(Ordering::Acquire) {
            return Err(io::Error::other("USB data listener is unavailable"));
        }
        let mut state = self.lock()?;
        let ports = state.ports()?;
        if state.entries.contains_key(&request.attachment) {
            return Err(io::Error::other(
                "USB attachment already exists; detach it before preparing again",
            ));
        }
        if state.entries.len() >= capacity(&ports) {
            return Err(io::Error::other("guest USB attachment limit reached"));
        }
        let port = ports
            .values()
            .find(|port| {
                port.is_available()
                    && port.is_compatible(request.speed)
                    && state
                        .entries
                        .values()
                        .all(|entry| entry.port != port.number)
            })
            .ok_or_else(|| io::Error::other("no compatible USB/IP VHCI port is available"))?
            .number;
        state.entries.insert(
            request.attachment,
            Entry {
                request,
                port,
                state: UsbAttachmentState::Prepared,
                consumed: false,
                expires: Some(Instant::now() + HANDOFF_TTL),
                error: None,
            },
        );
        Ok(())
    }

    pub(super) fn consume(&self, hello: &UsbDataHello) -> io::Result<()> {
        hello.ensure_valid()?;
        let mut state = self.lock()?;
        let entry = state.entry(hello.attachment, hello.generation)?;
        if entry.state != UsbAttachmentState::Prepared
            || entry.consumed
            || !entry.request.token.is_equal(&hello.token)
        {
            return Err(io::Error::other("invalid or consumed USB attachment token"));
        }
        entry.consumed = true;
        Ok(())
    }

    pub(super) fn attach(&self, hello: &UsbDataHello, socket: &File) -> io::Result<()> {
        let mut state = self.lock()?;
        let ports = state.ports()?;
        let entry = state.entry(hello.attachment, hello.generation)?;
        if entry.state != UsbAttachmentState::Prepared
            || !entry.consumed
            || !entry.request.token.is_equal(&hello.token)
            || !ports
                .get(&entry.port)
                .is_some_and(|port| port.is_available())
        {
            return Err(io::Error::other("USB attachment preparation changed"));
        }
        let port = entry.port;
        let request = entry.request.clone();
        state
            .driver
            .as_ref()
            .ok_or_else(|| io::Error::other("VHCI driver unavailable"))?
            .attach(port, socket, &request)?;
        let entry = state
            .entries
            .get_mut(&hello.attachment)
            .ok_or_else(|| io::Error::other("USB attachment disappeared"))?;
        entry.state = UsbAttachmentState::Attached;
        entry.expires = None;
        Ok(())
    }

    pub(super) fn fail(&self, hello: &UsbDataHello, error: &io::Error) {
        if let Ok(mut state) = self.lock()
            && let Ok(entry) = state.entry(hello.attachment, hello.generation)
            && entry.state == UsbAttachmentState::Prepared
            && entry.request.token.is_equal(&hello.token)
        {
            entry.state = UsbAttachmentState::Failed;
            entry.error = Some(diagnostic(error));
            entry.expires = Some(Instant::now() + HANDOFF_TTL);
        }
    }

    pub(crate) fn detach(&self, attachment: Uuid, generation: u64) -> io::Result<()> {
        let mut state = self.lock()?;
        state.expire(Instant::now());
        let Some(entry) = state.entries.get(&attachment) else {
            return Ok(());
        };
        if entry.request.generation != generation {
            return Err(io::Error::other("stale USB attachment generation"));
        }
        if entry.state != UsbAttachmentState::Prepared {
            let port = entry.port;
            let devid = entry.request.devid;
            let ports = state.ports()?;
            if let Some(current) = ports.get(&port).filter(|port| port.state != FREE) {
                if current.state == ATTACHED && current.devid != devid {
                    return Err(io::Error::other("USB/IP VHCI port ownership changed"));
                }
                state
                    .driver
                    .as_ref()
                    .ok_or_else(|| io::Error::other("VHCI driver unavailable"))?
                    .detach(port)?;
            }
        }
        state.entries.remove(&attachment);
        Ok(())
    }
}
