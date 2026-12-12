use anyhow::{Result, ensure};

use super::state::Pending;
use super::{Action, DeviceSession, iso};
use crate::header::{Header, SUBMIT, UNLINK, frame_length, unlink_reply};
use crate::{
    HEADER_BYTES, MAX_IN_FLIGHT_BYTES, MAX_ISO_PACKETS, MAX_PENDING, MAX_TRANSFER_BYTES,
    MAX_UNLINKS, TransferType,
};

// VHCI strips NO_TRANSFER_DMA_MAP before sending: the host must map its newly allocated buffer.
const WIRE_FLAGS: u32 = 0x00ff_03c3;
const SCATTER_GATHER: u32 = 0x0004_0000;

impl DeviceSession {
    /// Inspect one complete header without allocating a payload or committing request accounting.
    pub fn inspect_guest_header(&self, bytes: &[u8]) -> Result<usize> {
        let header = Header::parse(bytes)?;
        self.ensure_guest_base(&header)?;
        match header.command() {
            SUBMIT => {
                let (pending, packets) = self.prepare_submit(&header)?;
                frame_length(
                    if pending.direction == 0 {
                        pending.requested
                    } else {
                        0
                    },
                    packets,
                )
            }
            UNLINK => {
                self.ensure_unlink(&header)?;
                Ok(HEADER_BYTES)
            }
            _ => anyhow::bail!("unexpected guest USB/IP command"),
        }
    }

    /// Revalidate the complete frame atomically; the caller must close the transport on any error.
    pub fn accept_guest(&mut self, bytes: &[u8]) -> Result<Action> {
        ensure!(bytes.len() >= HEADER_BYTES, "truncated USB/IP request");
        let expected = self.inspect_guest_header(&bytes[..HEADER_BYTES])?;
        ensure!(
            bytes.len() == expected,
            "USB/IP request frame length mismatch"
        );
        let header = Header::parse(&bytes[..HEADER_BYTES])?;
        if header.command() == UNLINK {
            let target = header.word::<20>();
            let Some(pending) = self
                .pending
                .get_mut(&target)
                .filter(|pending| pending.unlink.is_none())
            else {
                return Ok(Action::ReplyToGuest(unlink_reply(header.sequence())));
            };
            pending.unlink = Some(header.sequence());
            self.unlinks.insert(header.sequence(), target);
        } else {
            let (mut pending, _) = self.prepare_submit(&header)?;
            let payload = if pending.direction == 0 {
                pending.requested
            } else {
                0
            };
            pending.packets = iso::submit(
                &bytes[HEADER_BYTES + payload..],
                pending.requested,
                pending.direction,
            )?;
            self.in_flight_bytes += pending.requested;
            self.pending.insert(header.sequence(), pending);
        }
        Ok(Action::Forward)
    }

    fn ensure_guest_base(&self, header: &Header<'_>) -> Result<()> {
        ensure!(
            header.device() == self.devid,
            "USB/IP request targets another device"
        );
        ensure!(
            header.direction() <= 1 && header.endpoint() <= 15,
            "invalid USB/IP direction or endpoint"
        );
        self.ensure_sequence_available(header.sequence())
    }

    fn ensure_unlink(&self, header: &Header<'_>) -> Result<()> {
        ensure!(
            header.direction() == 0 && header.endpoint() == 0,
            "invalid USB/IP UNLINK base fields"
        );
        header.ensure_zero(24)?;
        if self
            .pending
            .get(&header.word::<20>())
            .is_some_and(|pending| pending.unlink.is_none())
        {
            ensure!(
                self.unlinks.len() < MAX_UNLINKS,
                "USB/IP pending UNLINK limit reached"
            );
        }
        Ok(())
    }

    fn prepare_submit(&self, header: &Header<'_>) -> Result<(Pending, usize)> {
        let requested = header.bounded::<24>(MAX_TRANSFER_BYTES)?;
        let packets = header.bounded::<32>(MAX_ISO_PACKETS)?;
        let endpoint = self
            .active
            .endpoint(header.endpoint() as u8, header.direction())?;
        let flags = header.word::<20>();
        ensure!(
            flags & !WIRE_FLAGS == 0,
            "unsupported USB/IP transfer flags"
        );
        ensure!(
            flags & SCATTER_GATHER == 0
                || (endpoint.transfer_type == TransferType::Bulk && requested != 0),
            "scatter/gather requires a nonempty bulk request"
        );
        // Linux's no-SG-controller fallback must not free each scatterlist page as a standalone buffer.
        ensure!(
            flags & (SCATTER_GATHER | 0x100) != (SCATTER_GATHER | 0x100),
            "scatter/gather cannot request automatic transfer-buffer freeing"
        );
        ensure!(
            endpoint.transfer_type == TransferType::Isochronous || packets == 0,
            "non-ISO endpoint has ISO packet descriptors"
        );
        ensure!(header.signed::<36>() >= 0, "negative USB/IP interval");
        let change = if endpoint.transfer_type == TransferType::Control {
            self.control_change(header, requested)?
        } else {
            // VHCI copies stale setup bytes from reused URBs even for bulk/interrupt/ISO transfers.
            // Only the trusted endpoint type determines whether those bytes are a control request.
            None
        };
        self.ensure_layout_barrier(endpoint.interface, change)?;
        // Reject excess SUBMITs instead of waiting behind them and hiding an ordered-stream UNLINK.
        ensure!(
            self.pending.len() < MAX_PENDING,
            "USB/IP pending request limit reached"
        );
        ensure!(
            requested <= MAX_IN_FLIGHT_BYTES - self.in_flight_bytes,
            "USB/IP in-flight byte limit reached"
        );
        Ok((
            Pending {
                direction: header.direction(),
                transfer_type: endpoint.transfer_type,
                interface: endpoint.interface,
                requested,
                packets: Vec::new(),
                change,
                unlink: None,
            },
            packets,
        ))
    }
}
