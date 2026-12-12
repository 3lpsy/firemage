/// A failure of the host rather than a contradiction of a VM's network: the network it last
/// proved neither changed nor was disproved, so callers may wait for the host to recover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostUnavailable {
    /// Another process held the routing lock past the deadline.
    Lock,
    /// An `ip` or `nft` inspection, or the host's address list, could not be read.
    Inspection,
    /// A host-only target address is not assigned to this host right now.
    Target,
}

impl HostUnavailable {
    /// The marker anywhere in `error`'s chain.
    pub fn of(error: &anyhow::Error) -> Option<Self> {
        error.downcast_ref::<Self>().copied()
    }
}

impl std::fmt::Display for HostUnavailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Lock => "the host routing lock is busy",
            Self::Inspection => "host network inspection failed",
            Self::Target => "host-only target must be an address assigned to this host",
        })
    }
}

impl std::error::Error for HostUnavailable {}
