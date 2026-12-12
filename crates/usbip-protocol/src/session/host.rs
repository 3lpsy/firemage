use anyhow::{Result, ensure};

use super::state::Confirmation;
use super::{Action, DeviceSession, iso};
use crate::header::{Header, RET_SUBMIT, RET_UNLINK, frame_length};
use crate::{
    HEADER_BYTES, MAX_ISO_PACKETS, MAX_RECENT_COMPLETIONS, MAX_TRANSFER_BYTES, TransferType,
};

impl DeviceSession {
    /// Linux response base fields are zero; framing comes from the matching submitted request.
    pub fn inspect_host_header(&self, bytes: &[u8]) -> Result<usize> {
        let header = Header::parse(bytes)?;
        ensure!(
            header.device() == 0 && header.direction() == 0 && header.endpoint() == 0,
            "invalid USB/IP response base fields"
        );
        header.ensure_status::<20>()?;
        match header.command() {
            RET_SUBMIT => {
                let pending = self.find_submit(header.sequence())?;
                let actual = header.bounded::<24>(MAX_TRANSFER_BYTES)?;
                let packets = header.bounded::<32>(MAX_ISO_PACKETS)?;
                ensure!(
                    actual <= pending.requested,
                    "USB/IP completion exceeds requested bytes"
                );
                ensure!(
                    packets == pending.packets.len(),
                    "USB/IP completion packet count changed"
                );
                header.bounded::<36>(packets)?;
                header.ensure_zero(40)?;
                if pending.transfer_type == TransferType::Isochronous && packets == 0 {
                    ensure!(actual == 0, "empty ISO completion contains data");
                }
                frame_length(if pending.direction == 1 { actual } else { 0 }, packets)
            }
            RET_UNLINK => {
                ensure!(
                    self.unlinks.contains_key(&header.sequence()),
                    "unknown USB/IP UNLINK completion"
                );
                header.ensure_zero(24)?;
                Ok(HEADER_BYTES)
            }
            _ => anyhow::bail!("unexpected host USB/IP command"),
        }
    }

    /// Complete requests only after the entire response validates; accounting is unchanged on error.
    pub fn accept_host(&mut self, bytes: &[u8]) -> Result<Action> {
        ensure!(bytes.len() >= HEADER_BYTES, "truncated USB/IP response");
        let expected = self.inspect_host_header(&bytes[..HEADER_BYTES])?;
        ensure!(
            bytes.len() == expected,
            "USB/IP response frame length mismatch"
        );
        let header = Header::parse(&bytes[..HEADER_BYTES])?;
        if header.command() == RET_UNLINK {
            return self.complete_unlink(&header);
        }
        let pending = self.find_submit(header.sequence())?;
        let actual = header.word::<24>() as usize;
        let payload = if pending.direction == 1 { actual } else { 0 };
        iso::complete(&bytes[HEADER_BYTES + payload..], pending, actual)?;
        if let Some(change) = pending.change {
            // A failed mutation may leave physical state changed; close rather than guess its endpoint layout.
            ensure!(
                header.signed::<20>() == 0,
                "USB layout change failed; reconnect required"
            );
            ensure!(
                pending.unlink.is_none(),
                "USB layout change cancelled; reconnect required"
            );
            ensure!(
                self.confirmation.is_none(),
                "USB layout confirmation already pending"
            );
            // Linux can fall back to a raw control URB after helper failure; success does not prove cached layout.
            let layout = self.changed_layout(change)?;
            let expected = layout.observation()?;
            self.confirmation = Some(Confirmation {
                sequence: header.sequence(),
                layout,
            });
            return Ok(Action::ConfirmLayout {
                sequence: header.sequence(),
                expected,
            });
        }
        if self.remove_submit(header.sequence()).is_none() {
            self.recent
                .retain(|(sequence, _)| *sequence != header.sequence());
            return Ok(Action::DiscardLateCompletion);
        }
        Ok(Action::Forward)
    }

    fn complete_unlink(&mut self, header: &Header<'_>) -> Result<Action> {
        let target = self.unlinks[&header.sequence()];
        if let Some(pending) = self.pending.get(&target) {
            ensure!(
                pending.change.is_none(),
                "USB layout change cancelled; reconnect required"
            );
            // Never evict unresolved metadata: a wrapped/reused sequence must not alias a late completion.
            ensure!(
                header.signed::<20>() != 0 || self.recent.len() < MAX_RECENT_COMPLETIONS,
                "USB/IP unresolved completion limit reached; reconnect required"
            );
        } else {
            ensure!(
                header.signed::<20>() == 0,
                "completed USB request has a nonzero UNLINK result"
            );
        }
        self.unlinks.remove(&header.sequence());
        if let Some(pending) = self.remove_submit(target) {
            // Status zero can overtake an already queued SUBMIT completion; keep bounded framing metadata.
            if header.signed::<20>() == 0 {
                self.remember_cancelled(target, pending);
            }
        }
        Ok(Action::Forward)
    }
}
