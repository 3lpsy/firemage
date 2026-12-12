use anyhow::{Result, ensure};

use super::state::Change;
use super::{Action, DeviceSession};
use crate::LayoutObservation;
use crate::header::Header;

impl DeviceSession {
    /// Confirm only fresh host-cached state after identity revalidation; then forward the held completion.
    pub fn confirm_layout(
        &mut self,
        sequence: u32,
        observed: &LayoutObservation,
    ) -> Result<Action> {
        let confirmation = self
            .confirmation
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no USB layout confirmation pending"))?;
        ensure!(
            confirmation.sequence == sequence,
            "USB layout confirmation sequence mismatch"
        );
        confirmation
            .layout
            .observation()?
            .ensure_matches(observed)?;
        let pending = self
            .pending
            .get(&sequence)
            .ok_or_else(|| anyhow::anyhow!("USB layout request is no longer pending"))?;
        ensure!(
            pending.unlink.is_none(),
            "USB layout change cancelled; reconnect required"
        );
        self.active = self
            .confirmation
            .take()
            .ok_or_else(|| anyhow::anyhow!("USB layout confirmation disappeared"))?
            .layout;
        self.remove_submit(sequence);
        Ok(Action::Forward)
    }

    pub(super) fn control_change(
        &self,
        header: &Header<'_>,
        requested: usize,
    ) -> Result<Option<Change>> {
        let setup = header.setup();
        let value = u16::from_le_bytes([setup[2], setup[3]]);
        let index = u16::from_le_bytes([setup[4], setup[5]]);
        let length = u16::from_le_bytes([setup[6], setup[7]]) as usize;
        ensure!(
            length == requested,
            "control setup length does not match transfer length"
        );
        let direction = u32::from(setup[0] & 0x80 != 0 && length != 0);
        ensure!(
            direction == header.direction(),
            "control setup direction mismatch"
        );
        let change = if setup[0] == 0x23 && setup[1] == 3 && value == 4 {
            ensure!(
                length == 0 && header.endpoint() == 0,
                "invalid USB reset request"
            );
            // The kernel reset helper restores the prior layout; confirm cached state before releasing its result.
            Some(Change::Reset)
        } else if setup[0] & 0x60 == 0 {
            match setup[1] {
                5 => {
                    anyhow::bail!("SET_ADDRESS belongs to guest VHCI, not the physical host device")
                }
                9 => {
                    ensure!(
                        setup[0] == 0
                            && header.endpoint() == 0
                            && value <= 255
                            && index == 0
                            && length == 0,
                        "invalid SET_CONFIGURATION request"
                    );
                    self.layout.activate(value as u8, &[])?;
                    Some(Change::Configuration(value as u8))
                }
                11 => {
                    ensure!(
                        setup[0] == 1
                            && header.endpoint() == 0
                            && value <= 255
                            && index <= 255
                            && length == 0,
                        "invalid SET_INTERFACE request"
                    );
                    self.changed_layout(Change::Alternate(index as u8, value as u8))?;
                    Some(Change::Alternate(index as u8, value as u8))
                }
                _ => None,
            }
        } else {
            None
        };
        Ok(change)
    }

    pub(super) fn changed_layout(
        &self,
        change: Change,
    ) -> Result<crate::descriptors::ActiveLayout> {
        match change {
            Change::Configuration(configuration) => self.layout.activate(configuration, &[]),
            Change::Alternate(number, alternate) => {
                ensure!(
                    self.active.alternates.contains_key(&number),
                    "SET_INTERFACE targets an inactive interface"
                );
                let settings: Vec<_> = self
                    .active
                    .alternates
                    .iter()
                    .map(|(&interface, &current)| {
                        (
                            interface,
                            if interface == number {
                                alternate
                            } else {
                                current
                            },
                        )
                    })
                    .collect();
                self.layout.activate(self.active.configuration, &settings)
            }
            Change::Reset => {
                let settings: Vec<_> = self
                    .active
                    .alternates
                    .iter()
                    .map(|(&number, &alternate)| (number, alternate))
                    .collect();
                self.layout.activate(self.active.configuration, &settings)
            }
        }
    }

    pub(super) fn ensure_layout_barrier(
        &self,
        interface: Option<u8>,
        change: Option<Change>,
    ) -> Result<()> {
        for pending in self.pending.values() {
            if let Some(existing) = pending.change {
                ensure!(
                    change.is_none() && !existing.is_conflicting(interface),
                    "USB layout change is pending"
                );
            }
            if let Some(change) = change {
                ensure!(
                    !change.is_conflicting(pending.interface),
                    "USB layout change conflicts with a pending request"
                );
            }
        }
        Ok(())
    }
}
