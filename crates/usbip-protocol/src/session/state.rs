use std::collections::{BTreeMap, VecDeque};

use anyhow::{Result, ensure};

use crate::descriptors::ActiveLayout;
use crate::{DescriptorLayout, HEADER_BYTES, LayoutObservation, TransferType};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// Forward the accepted frame, or the held completion released by `confirm_layout`.
    Forward,
    /// Do not forward the request; send this bounded no-op UNLINK completion to the guest.
    ReplyToGuest([u8; HEADER_BYTES]),
    /// Consume a known completion whose URB was already retired by an UNLINK response.
    DiscardLateCompletion,
    /// Hold this completion until the trusted host independently observes and confirms its cached layout.
    ConfirmLayout {
        sequence: u32,
        expected: LayoutObservation,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Usage {
    pub pending_submits: usize,
    pub in_flight_bytes: usize,
    pub pending_unlinks: usize,
    /// Retired requests whose status-zero UNLINK may still be followed by a completion.
    pub recent_completions: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Change {
    Configuration(u8),
    Alternate(u8, u8),
    Reset,
}

impl Change {
    pub(super) fn is_conflicting(self, interface: Option<u8>) -> bool {
        match self {
            Self::Configuration(_) | Self::Reset => true,
            Self::Alternate(number, _) => interface == Some(number),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct IsoPacket {
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug)]
pub(super) struct Pending {
    pub direction: u32,
    pub transfer_type: TransferType,
    pub interface: Option<u8>,
    pub requested: usize,
    pub packets: Vec<IsoPacket>,
    pub change: Option<Change>,
    pub unlink: Option<u32>,
}

#[derive(Debug)]
pub(super) struct Confirmation {
    pub sequence: u32,
    pub layout: ActiveLayout,
}

#[derive(Debug)]
pub struct DeviceSession {
    pub(super) devid: u32,
    pub(super) layout: DescriptorLayout,
    pub(super) active: ActiveLayout,
    pub(super) pending: BTreeMap<u32, Pending>,
    pub(super) unlinks: BTreeMap<u32, u32>,
    pub(super) recent: VecDeque<(u32, Pending)>,
    pub(super) in_flight_bytes: usize,
    pub(super) confirmation: Option<Confirmation>,
}

impl DeviceSession {
    /// Initial state must be observed by the host after it claims the exact physical device.
    pub fn new(devid: u32, layout: DescriptorLayout, observed: &LayoutObservation) -> Result<Self> {
        ensure!(
            devid >> 16 != 0 && (1..=127).contains(&(devid & 0xffff)),
            "invalid host USB device identifier"
        );
        observed.ensure_bounds()?;
        let active = layout.activate(observed.configuration, &observed.alternates)?;
        active.observation()?.ensure_matches(observed)?;
        Ok(Self {
            devid,
            layout,
            active,
            pending: BTreeMap::new(),
            unlinks: BTreeMap::new(),
            recent: VecDeque::new(),
            in_flight_bytes: 0,
            confirmation: None,
        })
    }

    pub fn usage(&self) -> Usage {
        Usage {
            pending_submits: self.pending.len(),
            in_flight_bytes: self.in_flight_bytes,
            pending_unlinks: self.unlinks.len(),
            recent_completions: self.recent.len(),
        }
    }

    pub fn configuration(&self) -> u8 {
        self.active.configuration
    }

    pub fn alternate(&self, interface: u8) -> Option<u8> {
        self.active.alternates.get(&interface).copied()
    }

    pub(super) fn ensure_sequence_available(&self, sequence: u32) -> Result<()> {
        ensure!(
            !self.pending.contains_key(&sequence)
                && !self.unlinks.contains_key(&sequence)
                && !self.unlinks.values().any(|target| *target == sequence)
                && !self.recent.iter().any(|(target, _)| *target == sequence),
            "duplicate live USB/IP sequence"
        );
        Ok(())
    }

    pub(super) fn find_submit(&self, sequence: u32) -> Result<&Pending> {
        self.pending
            .get(&sequence)
            .or_else(|| {
                self.recent
                    .iter()
                    .find(|(target, _)| *target == sequence)
                    .map(|(_, pending)| pending)
            })
            .ok_or_else(|| anyhow::anyhow!("unknown USB/IP submit completion"))
    }

    pub(super) fn remember_cancelled(&mut self, sequence: u32, pending: Pending) {
        self.recent.push_back((sequence, pending));
    }

    pub(super) fn remove_submit(&mut self, sequence: u32) -> Option<Pending> {
        let pending = self.pending.remove(&sequence)?;
        self.in_flight_bytes -= pending.requested;
        Some(pending)
    }
}
