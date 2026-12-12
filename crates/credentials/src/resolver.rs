use crate::{AwsCredentials, MetadataProfile, ProviderSource};
use firemage_request_signing::SecretResolver;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

#[derive(Default)]
struct Cached {
    credentials: Option<AwsCredentials>,
    failed_at: Option<Instant>,
    stamp: Option<firemage_request_signing::ResolutionStamp>,
}

pub struct ResolvedAwsCredentials {
    pub credentials: AwsCredentials,
    pub stamp: Option<firemage_request_signing::ResolutionStamp>,
}

/// The caller supplies only host profiles already authorized for the provider owner.
pub struct Resolver {
    profiles: BTreeMap<String, MetadataProfile>,
    cache: BTreeMap<String, Mutex<Cached>>,
    client: reqwest::Client,
    routes: Option<std::sync::Arc<dyn crate::MetadataRouteResolver>>,
}
impl Resolver {
    pub fn new(profiles: BTreeMap<String, MetadataProfile>) -> anyhow::Result<Self> {
        for profile in profiles.values() {
            profile
                .ensure_valid()
                .map_err(|error| firemage_errors::invalid!("{error}"))?;
        }
        let cache = profiles
            .keys()
            .map(|name| (name.clone(), Mutex::new(Cached::default())))
            .collect();
        Ok(Self {
            profiles,
            routes: None,
            cache,
            client: firemage_outbound::metadata_client()?,
        })
    }
    pub fn with_metadata_routes(
        mut self,
        routes: std::sync::Arc<dyn crate::MetadataRouteResolver>,
    ) -> Self {
        self.routes = Some(routes);
        self
    }
    pub async fn resolve(
        &self,
        source: &ProviderSource,
        secrets: &dyn SecretResolver,
    ) -> anyhow::Result<AwsCredentials> {
        Ok(self.resolve_with_stamp(source, secrets).await?.credentials)
    }
    pub async fn resolve_with_stamp(
        &self,
        source: &ProviderSource,
        secrets: &dyn SecretResolver,
    ) -> anyhow::Result<ResolvedAwsCredentials> {
        source
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        match source {
            ProviderSource::VaultKv(_) => Err(firemage_errors::invalid!(
                "Vault provider resolves Secret values, not AWS credentials"
            )),
            ProviderSource::StoredAws {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
            } => {
                let names = source
                    .secret_names()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let batch = secrets
                    .resolve_batch(&names)
                    .await
                    .map_err(|_| firemage_errors::invalid!("AWS credentials unavailable"))?;
                let access_key = batch.value(access_key_secret).map(str::to_owned);
                let secret_key = batch.value(secret_key_secret).map(str::to_owned);
                let session_token = session_token_secret
                    .as_deref()
                    .map(|name| batch.value(name).map(str::to_owned))
                    .transpose()?;
                let credentials = AwsCredentials {
                    access_key: access_key
                        .map_err(|_| firemage_errors::invalid!("AWS credentials unavailable"))?,
                    secret_key: secret_key
                        .map_err(|_| firemage_errors::invalid!("AWS credentials unavailable"))?,
                    session_token,
                    expires_at: None,
                };
                credentials.ensure_valid()?;
                if !batch.stamp.dependencies.is_empty() {
                    secrets.ensure_current(&batch.stamp).await?;
                }
                Ok(ResolvedAwsCredentials {
                    credentials,
                    stamp: Some(batch.stamp),
                })
            }
            ProviderSource::Ec2ImdsV2 { profile } => {
                let config = self.profiles.get(profile).ok_or_else(|| {
                    firemage_errors::invalid!("metadata profile is not authorized")
                })?;
                // Refreshes share work within a profile without blocking unrelated profiles.
                let mut entry = self
                    .cache
                    .get(profile)
                    .ok_or_else(|| firemage_errors::invalid!("metadata profile is not authorized"))?
                    .lock()
                    .await;
                if let Some(credentials) = &entry.credentials
                    && credentials.is_fresh()
                    && match &entry.stamp {
                        Some(stamp) if !stamp.is_cacheable => false,
                        Some(stamp) if !stamp.dependencies.is_empty() => {
                            secrets.ensure_current(stamp).await.is_ok()
                        }
                        _ => true,
                    }
                {
                    return Ok(ResolvedAwsCredentials {
                        credentials: credentials.clone(),
                        stamp: entry.stamp.clone(),
                    });
                }
                anyhow::ensure!(
                    entry
                        .failed_at
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(5)),
                    "metadata credentials refresh backing off"
                );
                match crate::metadata::fetch_routed(
                    &self.client,
                    config,
                    self.routes.as_deref(),
                    secrets,
                )
                .await
                {
                    Ok((credentials, stamp)) => {
                        entry.credentials = Some(credentials.clone());
                        entry.failed_at = None;
                        entry.stamp = Some(stamp.clone());
                        Ok(ResolvedAwsCredentials {
                            credentials,
                            stamp: Some(stamp),
                        })
                    }
                    Err(_) => {
                        entry.failed_at = Some(Instant::now());
                        Err(firemage_errors::upstream!(
                            "metadata credentials unavailable"
                        ))
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
