use crate::{Vault, resolution_context::ResolutionContext};
use firemage_request_signing::{DependencyKind, ResolutionStamp, ResolvedSecrets};
use firemage_wire::SecretSource;
use std::{collections::BTreeMap, future::Future, pin::Pin, time::Instant};

impl Vault {
    /// One secret's value, redacted when formatted; callers read it with `expose`.
    pub async fn resolve(
        &self,
        owner: &str,
        name: &str,
    ) -> anyhow::Result<firemage_redact::Secret<String>> {
        Ok(firemage_redact::Secret::new(
            self.resolve_batch(owner, &[name.to_owned()])
                .await?
                .value(name)?
                .to_owned(),
        ))
    }

    pub async fn resolve_batch(
        &self,
        owner: &str,
        names: &[String],
    ) -> anyhow::Result<ResolvedSecrets> {
        firemage_wire::ensure_asset_id(owner)?;
        firemage_errors::ensure_valid!(names.len() <= 128, "secret batch exceeds 128 names");
        firemage_errors::ensure_state!(
            !firemage_queries::user(&self.db, owner).await?.disabled
                || self.direct_owner && owner == firemage_queries::DIRECT_OWNER_ID,
            "secret owner is disabled"
        );
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            let generation = firemage_queries::secret_refresh_generation(&self.db, owner).await?;
            let mut context = ResolutionContext::new(owner, generation);
            let mut values = BTreeMap::new();
            for name in names {
                values.insert(
                    name.clone(),
                    firemage_redact::Secret::new(self.resolve_name(&mut context, name).await?),
                );
            }
            self.ensure_current(owner, &context.stamp).await?;
            Ok(ResolvedSecrets {
                values,
                stamp: context.stamp,
            })
        })
        .await
        .map_err(|_| firemage_errors::upstream!("secret resolution timed out"))?
    }

    pub async fn ensure_current(&self, owner: &str, stamp: &ResolutionStamp) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(owner)?;
        firemage_errors::ensure_state!(
            !firemage_queries::user(&self.db, owner).await?.disabled
                || self.direct_owner && owner == firemage_queries::DIRECT_OWNER_ID,
            "secret owner is disabled"
        );
        firemage_errors::ensure_state!(
            stamp
                .expires_at
                .is_none_or(|deadline| deadline > Instant::now()),
            "secret resolution expired; refresh required"
        );
        for dependency in &stamp.dependencies {
            anyhow::ensure!(
                dependency.owner == owner,
                "secret dependency owner mismatch"
            );
            let (revision, incarnation) = match dependency.kind {
                DependencyKind::Secret => {
                    let row = firemage_queries::secret(&self.db, owner, &dependency.key).await?;
                    (u64::try_from(row.revision)?, row.incarnation)
                }
                DependencyKind::Provider => {
                    let row =
                        firemage_queries::credential_provider(&self.db, owner, &dependency.key)
                            .await?;
                    (u64::try_from(row.revision)?, row.id)
                }
                DependencyKind::Proxy => {
                    let row =
                        firemage_queries::upstream_proxy(&self.db, owner, &dependency.key).await?;
                    (u64::try_from(row.revision)?, row.id)
                }
                DependencyKind::Refresh => {
                    anyhow::ensure!(
                        dependency.key == "cache",
                        "invalid secret refresh dependency"
                    );
                    (
                        firemage_queries::secret_refresh_generation(&self.db, owner).await?,
                        String::new(),
                    )
                }
            };
            firemage_errors::ensure_state!(
                revision == dependency.revision && incarnation == dependency.incarnation,
                "secret dependency changed; resolve again"
            );
        }
        Ok(())
    }

    pub(crate) fn resolve_name<'a>(
        &'a self,
        context: &'a mut ResolutionContext,
        name: &'a str,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<String>> + Send + 'a>> {
        Box::pin(async move {
            firemage_wire::ensure_name(name)?;
            context.enter(DependencyKind::Secret, name)?;
            let result = async {
                let row = firemage_queries::secret(&self.db, &context.owner, name).await?;
                context.capture(DependencyKind::Secret, name, row.revision, &row.incarnation)?;
                let source: SecretSource = row
                    .source
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?
                    .unwrap_or_default();
                let value = match source {
                    SecretSource::Stored => self.decrypt(&row)?,
                    SecretSource::VaultKv(source) => self.resolve_remote(context, &source).await?,
                };
                firemage_wire::ensure_secret_value(&value)?;
                Ok(value)
            }
            .await;
            context.active.pop();
            result
        })
    }

    pub async fn put_source(
        &self,
        owner: &str,
        name: &str,
        input: &firemage_wire::SecretSourceUpdate,
    ) -> anyhow::Result<firemage_wire::SecretMetadata> {
        crate::vault::metadata(
            firemage_queries::put_secret_source(&self.db, owner, name, input).await?,
        )
    }

    /// Explicit checks resolve a fresh value and return only status, never credential bytes.
    pub async fn check(
        &self,
        owner: &str,
        name: &str,
    ) -> anyhow::Result<firemage_wire::SecretCheck> {
        let row = firemage_queries::secret(&self.db, owner, name).await?;
        self.refresh(owner, name).await?;
        let result = self.resolve(owner, name).await;
        let status = firemage_wire::SecretCheck {
            status: if result.is_ok() {
                firemage_wire::SecretCheckStatus::Available
            } else {
                firemage_wire::SecretCheckStatus::Unavailable
            },
            checked_at: Some(firemage_queries::now()),
            reason: result.err().map(|_| {
                "Secret resolution failed; verify provider access and dependencies".into()
            }),
        };
        let mut checks = self.remote.checks.lock().await;
        if checks.len() >= 128
            && let Some(oldest) = checks.keys().next().cloned()
        {
            checks.remove(&oldest);
        }
        checks.insert(
            (owner.to_owned(), name.to_owned()),
            (row.revision, row.incarnation, status.clone()),
        );
        Ok(status)
    }

    pub async fn refresh(&self, owner: &str, name: &str) -> anyhow::Result<()> {
        firemage_queries::refresh_secret_generation(&self.db, owner, name, self.direct_owner)
            .await?;
        self.remote.cache.refresh(owner).await;
        Ok(())
    }
}
