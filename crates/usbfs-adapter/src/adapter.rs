#![allow(unsafe_code)]
use crate::{
    abi::Device,
    control,
    framing::{Reader, Writer, number, response},
    observation::{Initial, Observer},
    transactions::Transactions,
};
use anyhow::{Result, ensure};
use firemage_usbip_protocol::{
    Action, DescriptorLayout, DeviceSession, LayoutObservation, TransferType,
};
use std::os::{
    fd::{AsRawFd, OwnedFd},
    unix::net::UnixStream,
};

struct Adapter {
    device: Device,
    transfers: Transactions,
    session: DeviceSession,
    layout: DescriptorLayout,
    observed: LayoutObservation,
    intervals: Vec<(u8, u32)>,
    observer: Observer,
    writer: Writer,
}
impl Drop for Adapter {
    fn drop(&mut self) {
        // close synchronously destroys all async URBs before their userspace allocations are released.
        drop(self.device.0.take());
    }
}

/// Runs only after confinement. The parent must retain the exact device's hub-port exclusion.
pub fn run(
    device: OwnedFd,
    mut wire: UnixStream,
    initial: Initial,
    mut observer: Observer,
    on_ready: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let layout = DescriptorLayout::parse(&initial.descriptors)?;
    let session = DeviceSession::new(initial.devid, layout.clone(), &initial.observed)?;
    let cached = observer.cached()?;
    ensure!(
        cached.observed == initial.observed,
        "USBFS initial cached layout changed"
    );
    let intervals = crate::periodic::intervals(&layout, &cached)?;
    let mut adapter = Adapter {
        device: Device(Some(device)),
        transfers: Transactions::default(),
        session,
        layout,
        observed: initial.observed,
        intervals,
        observer,
        writer: Writer::default(),
    };
    control::claim(&adapter.device, &adapter.observed)?;
    wire.set_nonblocking(true)?;
    on_ready()?;
    let mut reader = Reader::default();
    loop {
        // Always reap and parse UNLINK even when all pending transfer slots are occupied.
        while let Some(pointer) = adapter.device.reap()? {
            if let Some(reply) = adapter.transfers.reap(pointer)? {
                adapter.reply(reply)?;
            }
        }
        adapter.writer.write(&mut wire)?;
        let mut descriptors = [
            libc::pollfd {
                fd: wire.as_raw_fd(),
                events: libc::POLLIN
                    | if adapter.writer.is_pending() {
                        libc::POLLOUT
                    } else {
                        0
                    },
                revents: 0,
            },
            libc::pollfd {
                fd: adapter.device.fd()?,
                events: libc::POLLOUT,
                revents: 0,
            },
        ];
        let result = unsafe { libc::poll(descriptors.as_mut_ptr(), descriptors.len() as _, 100) };
        if result < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(
            descriptors
                .iter()
                .all(|fd| fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) == 0),
            "USBFS device or wire disconnected"
        );
        if descriptors[0].revents & libc::POLLIN != 0 {
            // Bound each read batch so a busy guest cannot starve physical completions.
            for _ in 0..128 {
                let Some(frame) = reader.read(&mut wire, &adapter.session)? else {
                    break;
                };
                adapter.receive(&frame)?;
            }
        }
    }
}

impl Adapter {
    fn receive(&mut self, frame: &[u8]) -> Result<()> {
        match self.session.accept_guest(frame)? {
            Action::ReplyToGuest(reply) => return self.writer.push(reply.to_vec()),
            Action::Forward => (),
            _ => anyhow::bail!("unexpected USBFS guest parser action"),
        }
        if number(frame, 0)? == 2 {
            if let Some(reply) =
                self.transfers
                    .unlink(&self.device, number(frame, 4)?, number(frame, 20)?)?
            {
                self.reply(reply)?;
            }
            return Ok(());
        }
        let sequence = number(frame, 4)?;
        if let Some(status) = control::special(&self.device, &self.layout, &self.observed, frame)? {
            return self.reply(response(3, sequence, status));
        }
        let endpoint = number(frame, 16)? as u8;
        let address = endpoint | if number(frame, 12)? == 1 { 0x80 } else { 0 };
        let kind = if endpoint == 0 {
            TransferType::Control
        } else {
            self.observed
                .endpoints
                .iter()
                .find(|entry| {
                    entry.address == address
                        || entry.transfer_type == TransferType::Control && entry.address == endpoint
                })
                .ok_or_else(|| anyhow::anyhow!("USBFS endpoint absent from observed layout"))?
                .transfer_type
        };
        let interval = self
            .intervals
            .iter()
            .find(|(endpoint, _)| *endpoint == address)
            .map(|(_, interval)| *interval)
            .unwrap_or(0);
        if let Some(reply) = self.transfers.submit(&self.device, frame, kind, interval)? {
            self.reply(reply)?;
        }
        Ok(())
    }
    fn reply(&mut self, frame: Vec<u8>) -> Result<()> {
        match self.session.accept_host(&frame)? {
            Action::Forward => (),
            Action::ConfirmLayout { sequence, .. } => {
                let cached = self.observer.cached()?;
                let intervals = crate::periodic::intervals(&self.layout, &cached)?;
                let observed = cached.observed;
                ensure!(
                    matches!(
                        self.session.confirm_layout(sequence, &observed)?,
                        Action::Forward
                    ),
                    "USBFS layout confirmation failed"
                );
                self.observed = observed;
                self.intervals = intervals;
            }
            _ => anyhow::bail!("unexpected USBFS response parser action"),
        }
        self.writer.push(frame)
    }
}
