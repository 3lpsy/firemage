use crate::Runtime;

const UNPROVEN_MARKER: &[u8] = b"unproven\n";
/// How the VM error of a network quarantine opens; a pending quarantine is recognized by it.
const OPENING: &str = "VM network recovery failed";

/// Marks an admission the verified VMM left unanswered instead of contradicting.
#[derive(Debug)]
pub(crate) struct Unanswered;

impl std::fmt::Display for Unanswered {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the VMM did not answer the NIC query")
    }
}

/// Marks a live, verified VMM whose state cannot be read at all, so its NIC cannot be asked.
#[derive(Debug)]
pub(crate) struct Unreadable;

impl std::fmt::Display for Unreadable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the VMM state cannot be read")
    }
}

impl std::error::Error for Unreadable {}

fn is_unanswered(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Unanswered>().is_some() || error.downcast_ref::<Unreadable>().is_some()
}

/// Whether a failed admission may keep the last proven network for the bounded grace: the VMM
/// left the NIC query or every probe unanswered, or the host was busy or unreadable.
pub(crate) fn is_graced(error: &anyhow::Error) -> bool {
    use firemage_network::HostUnavailable;
    is_unanswered(error)
        || matches!(
            HostUnavailable::of(error),
            Some(HostUnavailable::Lock | HostUnavailable::Inspection)
        )
}

/// When a fence the host refuses may stop the VMM: a busy routing lock or a VMM that stopped
/// answering says nothing against the guest, so neither alone stops it.
pub(crate) fn spare(error: &anyhow::Error) -> crate::networks::Spare {
    use crate::networks::Spare;
    if error.downcast_ref::<Unreadable>().is_some() {
        Spare::Always
    } else if firemage_network::HostUnavailable::of(error)
        == Some(firemage_network::HostUnavailable::Lock)
    {
        Spare::LockBusy
    } else {
        Spare::Never
    }
}

/// Why a VM's network was fenced. Only `Unproven` may reopen without an explicit Refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuarantineCause {
    /// The verified VMM gave no answer or the host could not be checked, so the last proof was
    /// neither renewed nor contradicted.
    Unproven,
    /// The process, NIC, TAP, MAC or routing differs from what Firemage owns, or the cause is unknown.
    Refuted,
}

impl QuarantineCause {
    pub(crate) fn of(error: &anyhow::Error) -> Self {
        if is_unanswered(error) || firemage_network::HostUnavailable::of(error).is_some() {
            Self::Unproven
        } else {
            Self::Refuted
        }
    }

    /// The durable marker's content. A refuted marker is empty, as every marker once was.
    pub(crate) fn marker(self) -> &'static [u8] {
        match self {
            Self::Unproven => UNPROVEN_MARKER,
            Self::Refuted => b"",
        }
    }

    pub(crate) fn from_marker(content: &[u8]) -> Self {
        if content == UNPROVEN_MARKER {
            Self::Unproven
        } else {
            Self::Refuted
        }
    }

    pub(crate) fn message(self, error: &anyhow::Error) -> String {
        let advice = match self {
            Self::Unproven if firemage_network::HostUnavailable::of(error).is_some() => {
                "Access reopens by itself once the host check passes; Refresh retries now."
            }
            Self::Unproven => "Access reopens by itself once the VMM answers; Refresh retries now.",
            Self::Refuted => {
                "Repair the VM configuration or host networking, then Refresh or restart the VM."
            }
        };
        format!("{OPENING}; access is quarantined: {error:#}. {advice}")
    }
}

impl Runtime {
    /// The recorded cause of a pending quarantine; an unreadable or missing marker is refuted.
    pub(crate) fn quarantine_cause(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> Option<QuarantineCause> {
        if !self.is_egress_recovery_pending(row) {
            return None;
        }
        // Other fences share the marker; one whose own rewrite failed is known by its error.
        if row
            .error
            .as_deref()
            .is_some_and(|error| !error.starts_with(OPENING))
        {
            return Some(QuarantineCause::Refuted);
        }
        Some(
            std::fs::read(self.egress_pending(&row.id))
                .map_or(QuarantineCause::Refuted, |content| {
                    QuarantineCause::from_marker(&content)
                }),
        )
    }

    /// A refuted quarantine never weakens: only a new or still unproven one records `Unproven`.
    pub(super) fn next_quarantine_cause(
        &self,
        row: &firemage_orm::vms::Model,
        error: &anyhow::Error,
    ) -> QuarantineCause {
        match (QuarantineCause::of(error), self.quarantine_cause(row)) {
            (QuarantineCause::Unproven, None | Some(QuarantineCause::Unproven)) => {
                QuarantineCause::Unproven
            }
            _ => QuarantineCause::Refuted,
        }
    }
}
