use super::{
    driver::Driver,
    ports::{ATTACHED, CONNECTING, Port},
};
use firemage_guest_control_protocol::{UsbAttachmentState, UsbAttachmentStatus, UsbPrepare};
use std::{
    collections::BTreeMap,
    io,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) const HANDOFF_TTL: Duration = Duration::from_secs(10);

pub(super) struct Entry {
    pub(super) request: UsbPrepare,
    pub(super) port: u32,
    pub(super) state: UsbAttachmentState,
    pub(super) consumed: bool,
    pub(super) expires: Option<Instant>,
    pub(super) error: Option<String>,
}

impl Entry {
    pub(super) fn status(&self) -> UsbAttachmentStatus {
        UsbAttachmentStatus {
            attachment: self.request.attachment,
            generation: self.request.generation,
            port: self.port,
            state: self.state,
            error: self.error.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) driver: Option<Driver>,
    pub(super) entries: BTreeMap<Uuid, Entry>,
}

impl State {
    pub(super) fn ports(&mut self) -> io::Result<BTreeMap<u32, Port>> {
        self.expire(Instant::now());
        let driver = match &mut self.driver {
            Some(driver) => driver,
            None => self.driver.insert(Driver::open()?),
        };
        let result = driver.ports();
        if result.is_err() {
            self.driver = None;
        }
        let ports = result?;
        self.entries.retain(|_, entry| {
            ports.get(&entry.port).is_some_and(|port| {
                entry.state != UsbAttachmentState::Attached
                    || port.state == CONNECTING
                    || (port.state == ATTACHED && port.devid == entry.request.devid)
            })
        });
        Ok(ports)
    }

    pub(super) fn expire(&mut self, now: Instant) {
        self.entries
            .retain(|_, entry| entry.expires.is_none_or(|deadline| deadline > now));
    }

    pub(super) fn entry(&mut self, attachment: Uuid, generation: u64) -> io::Result<&mut Entry> {
        self.expire(Instant::now());
        let entry = self
            .entries
            .get_mut(&attachment)
            .ok_or_else(|| io::Error::other("unknown or expired USB attachment"))?;
        if entry.request.generation != generation {
            return Err(io::Error::other("stale USB attachment generation"));
        }
        Ok(entry)
    }
}

pub(super) fn diagnostic(error: impl std::fmt::Display) -> String {
    error
        .to_string()
        .chars()
        .filter(|character| !character.is_control())
        .take(256)
        .collect()
}
