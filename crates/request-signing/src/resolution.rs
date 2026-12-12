use std::{collections::BTreeMap, time::Instant};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DependencyKind {
    Secret,
    Refresh,
    Provider,
    Proxy,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DependencyRevision {
    pub owner: String,
    pub kind: DependencyKind,
    pub key: String,
    pub revision: u64,
    pub incarnation: String,
}

/// Cache permission is separate from the earliest deadline of any captured dependency.
#[derive(Clone, Debug)]
pub struct ResolutionStamp {
    pub is_cacheable: bool,
    pub dependencies: Vec<DependencyRevision>,
    pub expires_at: Option<Instant>,
}

#[derive(Clone, Debug)]
pub struct ResolvedSecrets {
    pub values: BTreeMap<String, firemage_redact::Secret<String>>,
    pub stamp: ResolutionStamp,
}

impl ResolvedSecrets {
    pub fn value(&self, name: &str) -> anyhow::Result<&str> {
        self.values
            .get(name)
            .map(|value| value.expose().as_str())
            .ok_or_else(|| anyhow::anyhow!("secret was not captured in this operation"))
    }
}

// An immutable batch is used only inside the operation whose caller checked its stamp.
#[async_trait::async_trait]
impl crate::SecretResolver for ResolvedSecrets {
    async fn resolve(&self, name: &str) -> anyhow::Result<firemage_redact::Secret<String>> {
        Ok(firemage_redact::Secret::new(self.value(name)?.to_owned()))
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedAwsSigning {
    pub access_key: firemage_redact::Secret<String>,
    pub secret_key: firemage_redact::Secret<String>,
    pub session_token: Option<firemage_redact::Secret<String>>,
    pub stamp: ResolutionStamp,
}
impl ResolvedAwsSigning {
    pub fn into_secrets(self) -> ResolvedSecrets {
        let mut values = BTreeMap::from([
            ("access-key".into(), self.access_key),
            ("secret-key".into(), self.secret_key),
        ]);
        if let Some(token) = self.session_token {
            values.insert("session-token".into(), token);
        }
        ResolvedSecrets {
            values,
            stamp: self.stamp,
        }
    }
}

impl ResolutionStamp {
    pub fn merge(&mut self, other: &Self) -> anyhow::Result<()> {
        for dependency in &other.dependencies {
            if let Some(previous) = self.dependencies.iter().find(|previous| {
                previous.owner == dependency.owner
                    && previous.kind == dependency.kind
                    && previous.key == dependency.key
            }) {
                anyhow::ensure!(
                    previous == dependency,
                    "credential dependency changed during resolution"
                );
            } else {
                anyhow::ensure!(
                    self.dependencies.len() < 4096,
                    "credential dependency limit exceeded"
                );
                self.dependencies.push(dependency.clone());
            }
        }
        self.is_cacheable &= other.is_cacheable;
        self.expires_at = match (self.expires_at, other.expires_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Ok(())
    }
}
