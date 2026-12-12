use crate::remote_cache::{Document, DocumentKey};
use firemage_request_signing::{DependencyKind, DependencyRevision, ResolutionStamp};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub(crate) struct ResolutionContext {
    pub owner: String,
    pub refresh_generation: u64,
    pub active: Vec<(DependencyKind, String)>,
    pub stamp: ResolutionStamp,
    pub documents: BTreeMap<DocumentKey, Document>,
}

impl ResolutionContext {
    pub fn new(owner: &str, generation: u64) -> Self {
        Self {
            owner: owner.into(),
            refresh_generation: generation,
            active: Vec::new(),
            documents: BTreeMap::new(),
            stamp: ResolutionStamp {
                is_cacheable: true,
                expires_at: None,
                dependencies: vec![DependencyRevision {
                    owner: owner.into(),
                    kind: DependencyKind::Refresh,
                    key: "cache".into(),
                    revision: generation,
                    incarnation: String::new(),
                }],
            },
        }
    }

    pub fn enter(&mut self, kind: DependencyKind, key: &str) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            self.active.len() < 32,
            "secret resolution exceeds depth 32"
        );
        let node = (kind, key.to_owned());
        firemage_errors::ensure_valid!(
            !self.active.contains(&node),
            "secret dependency cycle: {:?} -> {:?}",
            self.active,
            node
        );
        self.active.push(node);
        Ok(())
    }

    pub fn capture(
        &mut self,
        kind: DependencyKind,
        key: &str,
        revision: i64,
        incarnation: &str,
    ) -> anyhow::Result<()> {
        let dependency = DependencyRevision {
            owner: self.owner.clone(),
            kind,
            key: key.into(),
            revision: u64::try_from(revision)?,
            incarnation: incarnation.into(),
        };
        if let Some(previous) = self
            .stamp
            .dependencies
            .iter()
            .find(|entry| entry.kind == dependency.kind && entry.key == dependency.key)
        {
            firemage_errors::ensure_state!(
                previous == &dependency,
                "secret dependency changed during resolution"
            );
        } else {
            self.stamp.dependencies.push(dependency);
        }
        Ok(())
    }

    pub fn merge(&mut self, stamp: &ResolutionStamp) -> anyhow::Result<()> {
        for dependency in &stamp.dependencies {
            anyhow::ensure!(
                dependency.owner == self.owner,
                "secret dependency owner mismatch"
            );
            self.capture(
                dependency.kind.clone(),
                &dependency.key,
                i64::try_from(dependency.revision)?,
                &dependency.incarnation,
            )?;
        }
        self.stamp.is_cacheable &= stamp.is_cacheable;
        self.stamp.expires_at = match (self.stamp.expires_at, stamp.expires_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Ok(())
    }

    pub fn limit_ttl(&mut self, ttl: u16) {
        if ttl == 0 {
            self.stamp.is_cacheable = false;
        } else {
            let deadline = Instant::now() + Duration::from_secs(ttl.into());
            self.stamp.expires_at = Some(
                self.stamp
                    .expires_at
                    .map_or(deadline, |current| current.min(deadline)),
            );
        }
    }
}
