use crate::{HostEndpoint, ReservedPeers};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub name: String,
    pub path: PathBuf,
    pub owners: Vec<String>,
    pub uid: u32,
    pub gid: u32,
    /// Locks the socket peer; omitted means discovery from the socket owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_uid: Option<u32>,
}

/// Created only by an owner check against host configuration, never deserialized from a policy.
#[derive(Clone, Debug)]
pub struct ResolvedGrant {
    grant: Grant,
    reserved: ReservedPeers,
}
impl ResolvedGrant {
    pub fn name(&self) -> &str {
        &self.grant.name
    }
    pub fn endpoint(&self) -> HostEndpoint {
        HostEndpoint {
            path: self.grant.path.clone(),
            uid: self.grant.uid,
            gid: self.grant.gid,
            peer_uid: self.grant.peer_uid,
            reserved: self.reserved.clone(),
        }
    }
}

pub fn validate_grants(grants: &[Grant]) -> Result<()> {
    ensure!(
        grants.len() <= 64,
        "at most 64 Unix tunnel grants are supported"
    );
    let mut names = HashSet::new();
    for grant in grants {
        ensure!(
            !grant.name.is_empty()
                && grant.name.len() <= 64
                && grant
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                && names.insert(&grant.name),
            "invalid or duplicate Unix tunnel grant name"
        );
        ensure!(
            !grant.owners.is_empty() && grant.owners.len() <= 64,
            "Unix tunnel grants require 1-64 owners"
        );
        let mut owners = HashSet::new();
        for owner in &grant.owners {
            ensure!(
                uuid::Uuid::parse_str(owner).is_ok() && owners.insert(owner),
                "invalid or duplicate Unix tunnel grant owner"
            );
        }
        ensure!(
            grant.uid > 0
                && grant.uid < u32::MAX
                && grant.gid > 0
                && grant.gid < u32::MAX
                && grant.peer_uid.is_none_or(|uid| uid < u32::MAX),
            "invalid Unix tunnel host identity"
        );
        crate::path::ensure_syntax(&grant.path)?;
    }
    Ok(())
}

/// Resolves `name` for `owner`; `reserved` holds the host identities discovery must refuse.
pub fn authorize(
    grants: &[Grant],
    reserved: &ReservedPeers,
    owner: &str,
    name: &str,
) -> Result<ResolvedGrant> {
    validate_grants(grants)?;
    let grant = grants
        .iter()
        .find(|g| g.name == name && g.owners.iter().any(|id| id == owner))
        .ok_or_else(|| anyhow::anyhow!("Unix socket grant unavailable"))?;
    Ok(ResolvedGrant {
        grant: grant.clone(),
        reserved: reserved.clone(),
    })
}
