use crate::{
    HostEndpoint,
    decide::{self, Peer, PeerSource},
    inspect::{self, Inspection},
    pins,
};
use anyhow::Result;

/// One connection's expected peer and, when discovered, the inspection to pin on success.
pub(crate) struct Attempt {
    pub peer: Peer,
    inspection: Option<Inspection>,
}

/// An explicit `peer_uid` is used as is. Otherwise the parent inspects the path itself and
/// decides from kernel metadata; the connector, which shares worker identities, never chooses.
pub(crate) fn prepare(endpoint: &HostEndpoint) -> Result<Attempt> {
    if let Some(uid) = endpoint.peer_uid {
        return Ok(Attempt {
            peer: Peer {
                uid,
                source: PeerSource::Configured,
            },
            inspection: None,
        });
    }
    let inspection = inspect::inspect(&endpoint.path)?;
    let peer = decide::decide(
        &inspection.facts,
        None,
        endpoint.uid,
        &endpoint.reserved,
        pins::pinned(&endpoint.path)?.as_ref(),
    )?;
    Ok(Attempt {
        peer,
        inspection: Some(inspection),
    })
}

impl Attempt {
    pub(crate) fn succeeded(self, endpoint: &HostEndpoint) -> Result<()> {
        pins::clear_failure(&endpoint.path);
        if let Some(inspection) = self.inspection {
            pins::store(inspection, self.peer.uid)?;
        }
        Ok(())
    }
}

/// Keeps the detailed reason for administrators; callers only ever see generic errors.
pub(crate) fn record(
    endpoint: &HostEndpoint,
    expected: Option<u32>,
    listener: Option<u32>,
    error: &anyhow::Error,
) {
    let path = endpoint.path.display();
    let detail = match (expected, inspect::inspect(&endpoint.path)) {
        (Some(expected), Ok(inspection)) => decide::diagnose(&inspection.facts, expected, listener),
        _ if error.to_string().starts_with("socket ") => error.to_string(),
        _ => format!("socket {path}: {error}"),
    };
    if pins::last_failure(&endpoint.path).as_deref() != Some(detail.as_str()) {
        tracing::warn!(socket = %path, "{detail}");
    }
    pins::record_failure(&endpoint.path, detail);
}

/// A metadata-only view of an endpoint. It never connects and never pins.
#[derive(Clone, Debug)]
pub struct Observation {
    /// `present`, `missing` or `unavailable`.
    pub status: &'static str,
    pub peer: Option<Peer>,
    pub error: Option<String>,
}

/// Metadata observation of a granted socket.
pub fn observe(grant: &crate::ResolvedGrant) -> Observation {
    observe_endpoint(&grant.endpoint())
}

pub fn observe_endpoint(endpoint: &HostEndpoint) -> Observation {
    let configured = endpoint.peer_uid.map(|uid| Peer {
        uid,
        source: PeerSource::Configured,
    });
    let inspection = match inspect::inspect(&endpoint.path) {
        Ok(inspection) => inspection,
        Err(error) => {
            let is_missing = error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            return Observation {
                status: if is_missing { "missing" } else { "unavailable" },
                peer: configured,
                error: Some(format!("socket {}: {error}", endpoint.path.display())),
            };
        }
    };
    let decided = pins::pinned(&endpoint.path)
        .and_then(|pin| {
            decide::decide(
                &inspection.facts,
                endpoint.peer_uid,
                endpoint.uid,
                &endpoint.reserved,
                pin.as_ref(),
            )
        })
        .and_then(|peer| decide::ensure_metadata(&inspection.facts, peer.uid).map(|()| peer));
    match decided {
        Ok(peer) => Observation {
            status: "present",
            peer: Some(peer),
            error: None,
        },
        Err(error) => Observation {
            status: "unavailable",
            peer: configured,
            error: Some(error.to_string()),
        },
    }
}

/// The peer connections are held to now: the configured uid, or the discovered uid pinned to
/// the socket's current inode by a verified connection.
pub fn accepted_peer(endpoint: &HostEndpoint) -> Option<Peer> {
    if let Some(uid) = endpoint.peer_uid {
        return Some(Peer {
            uid,
            source: PeerSource::Configured,
        });
    }
    let pin = pins::pinned(&endpoint.path).ok()??;
    let facts = inspect::inspect(&endpoint.path).ok()?.facts;
    ((facts.device, facts.inode) == (pin.device, pin.inode)).then_some(Peer {
        uid: pin.uid,
        source: PeerSource::Discovered,
    })
}

/// Whether a failed attempt is worth recording; cancellation and deadlines are not identity facts.
pub(crate) fn is_recorded(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    !text.ends_with("cancelled") && !text.ends_with("timed out")
}
