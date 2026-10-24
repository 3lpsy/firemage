use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

/// Host identities discovery never accepts as a socket peer; an explicit `peer_uid` bypasses it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReservedPeers {
    uids: BTreeSet<u32>,
    ranges: Vec<(u32, u32)>,
}
impl ReservedPeers {
    pub fn uid(mut self, uid: u32) -> Self {
        self.uids.insert(uid);
        self
    }
    /// Reserves `count` identities starting at `first`.
    pub fn range(mut self, first: u32, count: u32) -> Self {
        self.ranges.push((first, first.saturating_add(count)));
        self
    }
    pub fn is_reserved(&self, uid: u32) -> bool {
        self.uids.contains(&uid)
            || self
                .ranges
                .iter()
                .any(|(first, end)| (*first..*end).contains(&uid))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PeerSource {
    Configured,
    Discovered,
}

/// The peer uid one connection must prove through the socket owner and `SO_PEERCRED`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer {
    pub uid: u32,
    pub source: PeerSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryFacts {
    pub path: PathBuf,
    pub uid: u32,
    pub mode: u32,
}

/// Kernel `stat` results for a socket path, taken by the parent without connecting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketFacts {
    pub path: PathBuf,
    pub ancestors: Vec<DirectoryFacts>,
    pub owner: u32,
    pub device: u64,
    pub inode: u64,
}

/// A previously proven peer for one socket inode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinnedPeer {
    pub device: u64,
    pub inode: u64,
    pub uid: u32,
}

/// Chooses the expected peer. A configured uid is used as is; otherwise the socket owner,
/// provided its directories are trusted, its inode kept its owner, and it is not reserved.
pub fn decide(
    facts: &SocketFacts,
    configured: Option<u32>,
    connector: u32,
    reserved: &ReservedPeers,
    pinned: Option<&PinnedPeer>,
) -> Result<Peer> {
    if let Some(uid) = configured {
        return Ok(Peer {
            uid,
            source: PeerSource::Configured,
        });
    }
    let candidate = facts.owner;
    ensure_directories(facts, candidate)?;
    let path = facts.path.display();
    if let Some(pin) = pinned.filter(|pin| (pin.device, pin.inode) == (facts.device, facts.inode))
        && pin.uid != candidate
    {
        bail!(
            "socket {path}: owner changed from uid {} to uid {candidate} without replacing the socket",
            pin.uid
        );
    }
    if candidate == connector {
        bail!(
            "socket {path}: owner uid {candidate} is the connector identity; set peer_uid to allow it"
        );
    }
    if reserved.is_reserved(candidate) {
        bail!(
            "socket {path}: owner uid {candidate} is reserved for Firemage workers or VMs; set peer_uid to allow it"
        );
    }
    Ok(Peer {
        uid: candidate,
        source: PeerSource::Discovered,
    })
}

/// The metadata rule the connector enforces: owned by `peer`, parents root or `peer` owned
/// and not group/other writable.
pub fn ensure_metadata(facts: &SocketFacts, peer: u32) -> Result<()> {
    ensure_directories(facts, peer)?;
    if facts.owner != peer {
        bail!(
            "socket {}: expected peer uid {peer}, found socket owner uid {}; set peer_uid = {} or omit it",
            facts.path.display(),
            facts.owner,
            facts.owner
        );
    }
    Ok(())
}

fn ensure_directories(facts: &SocketFacts, peer: u32) -> Result<()> {
    if let Some(directory) = facts
        .ancestors
        .iter()
        .find(|dir| (dir.uid != 0 && dir.uid != peer) || dir.mode & 0o022 != 0)
    {
        bail!(
            "socket {}: directory {} is owned by uid {} with mode {:04o}; parents must be owned by root or the socket owner and not group/other writable",
            facts.path.display(),
            directory.path.display(),
            directory.uid,
            directory.mode & 0o7777
        );
    }
    Ok(())
}

/// Explains a failed connection from the parent's facts and the listener uid the connector saw.
pub fn diagnose(facts: &SocketFacts, expected: u32, listener: Option<u32>) -> String {
    let path = facts.path.display();
    let owner = facts.owner;
    match listener {
        Some(listener) if listener != owner => format!(
            "socket {path}: socket owner uid {owner} differs from listener uid {listener}; the socket and its listener must belong to one account"
        ),
        Some(listener) if listener != expected => format!(
            "socket {path}: expected peer uid {expected}, found socket owner uid {owner} and listener uid {listener} (SO_PEERCRED); set peer_uid = {listener} or omit it"
        ),
        _ => match ensure_metadata(facts, expected) {
            Err(error) => error.to_string(),
            Ok(()) => format!("socket {path}: the connector could not reach peer uid {expected}"),
        },
    }
}
