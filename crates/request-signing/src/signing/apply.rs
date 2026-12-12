use crate::{SigningConfig, ValueSource};
use hmac::{Hmac, Mac};
use http::HeaderMap;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::SystemTime};

/// A referenced secret could not be resolved; the name and cause stay out of the message.
#[derive(Debug)]
pub struct CredentialUnavailable;

impl std::fmt::Display for CredentialUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("outbound credential unavailable")
    }
}

impl std::error::Error for CredentialUnavailable {}

#[async_trait::async_trait]
pub trait SecretResolver: Send + Sync {
    /// The named secret, redacted when formatted; consumers read it with `expose`.
    async fn resolve(&self, name: &str) -> anyhow::Result<firemage_redact::Secret<String>>;

    async fn resolve_aws(&self, _: &str) -> anyhow::Result<crate::ResolvedAwsSigning> {
        anyhow::bail!("AWS provider resolution is not authorized here")
    }

    /// Retained transports use this handle to reauthorize captured dependencies.
    fn owned_resolver(&self) -> Option<std::sync::Arc<dyn SecretResolver>> {
        None
    }

    /// Default adapters provide values for this operation only, without a reusable lease.
    async fn resolve_batch(&self, names: &[String]) -> anyhow::Result<crate::ResolvedSecrets> {
        let mut values = BTreeMap::new();
        for name in names {
            values.insert(name.clone(), self.resolve(name).await?);
        }
        Ok(crate::ResolvedSecrets {
            values,
            stamp: crate::ResolutionStamp {
                is_cacheable: false,
                dependencies: Vec::new(),
                expires_at: None,
            },
        })
    }

    async fn ensure_current(&self, _: &crate::ResolutionStamp) -> anyhow::Result<()> {
        anyhow::bail!("this secret resolver does not support reusable dependency leases")
    }
}
pub async fn resolve(
    source: &ValueSource,
    resolver: &dyn SecretResolver,
) -> anyhow::Result<String> {
    match source {
        ValueSource::Literal(value) => Ok(value.clone()),
        ValueSource::Secret { secret, prefix } => {
            let value = resolver
                .resolve(secret)
                .await
                .map_err(|_| CredentialUnavailable)?;
            Ok(format!("{prefix}{}", value.expose()))
        }
    }
}
pub async fn apply(
    resolver: &dyn SecretResolver,
    injections: &BTreeMap<String, ValueSource>,
    signing: Option<&SigningConfig>,
    method: &str,
    url: &str,
    headers: &mut HeaderMap,
    body: &[u8],
) -> anyhow::Result<()> {
    crate::validate(injections, signing)?;
    http::Method::from_bytes(method.as_bytes())
        .map_err(|_| anyhow::anyhow!("invalid signing method"))?;
    let parsed = url::Url::parse(url).map_err(|_| anyhow::anyhow!("invalid signing URL"))?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "http" | "https")
            && parsed.host_str().is_some()
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.fragment().is_none(),
        "invalid signing URL"
    );

    let mut names: Vec<String> = injections
        .values()
        .chain(signing.into_iter().flat_map(|signing| signing.sources()))
        .filter_map(|source| source.secret_name().map(str::to_owned))
        .collect();
    names.sort_unstable();
    names.dedup();
    let batch = resolver
        .resolve_batch(&names)
        .await
        .map_err(|_| CredentialUnavailable)?;
    let captured: &dyn SecretResolver = &batch;
    for (name, source) in injections {
        let value = resolve(source, captured).await?;
        set_header(headers, name, &value)?;
    }
    if let Some(signing) = signing {
        match signing {
            SigningConfig::AwsProvider {
                region,
                service,
                provider,
            } => {
                let resolved = resolver
                    .resolve_aws(provider)
                    .await
                    .map_err(|_| CredentialUnavailable)?;
                let session_token = resolved
                    .session_token
                    .as_ref()
                    .map(|_| ValueSource::Secret {
                        secret: "session-token".into(),
                        prefix: String::new(),
                    });
                let credentials = resolved.into_secrets();
                let config = SigningConfig::AwsSigv4 {
                    region: region.clone(),
                    service: service.clone(),
                    access_key: ValueSource::Secret {
                        secret: "access-key".into(),
                        prefix: String::new(),
                    },
                    secret_key: ValueSource::Secret {
                        secret: "secret-key".into(),
                        prefix: String::new(),
                    },
                    session_token,
                };
                super::aws::apply(
                    &credentials,
                    &config,
                    method,
                    url,
                    headers,
                    body,
                    SystemTime::now(),
                )
                .await?;
                resolver
                    .ensure_current(&credentials.stamp)
                    .await
                    .map_err(|_| CredentialUnavailable)?;
            }
            SigningConfig::AwsSigv4 { .. } => {
                super::aws::apply(
                    captured,
                    signing,
                    method,
                    url,
                    headers,
                    body,
                    SystemTime::now(),
                )
                .await?
            }
            SigningConfig::HmacSha256 {
                key,
                header,
                prefix,
            } => {
                let timestamp = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)?
                    .as_secs()
                    .to_string();
                // HTTP preserves query bytes that URL serialization may percent-encode.
                let uri: http::Uri = url
                    .parse()
                    .map_err(|_| anyhow::anyhow!("invalid signing URI"))?;
                let target = uri.path_and_query().map_or("/", |target| target.as_str());
                let canonical = format!(
                    "{method}\n{target}\n{timestamp}\n{}",
                    hex::encode(Sha256::digest(body))
                );
                let key = resolve(key, captured).await?;
                let signature = hmac(key.as_bytes(), canonical.as_bytes())?;
                set_header(headers, "x-firemage-date", &timestamp)?;
                set_header(
                    headers,
                    header,
                    &format!("{prefix}{}", hex::encode(signature)),
                )?;
            }
        }
    }
    if !batch.stamp.dependencies.is_empty() {
        resolver
            .ensure_current(&batch.stamp)
            .await
            .map_err(|_| CredentialUnavailable)?;
    }
    Ok(())
}
pub(super) fn hmac(key: &[u8], value: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("invalid HMAC signing key"))?;
    mac.update(value);
    Ok(mac.finalize().into_bytes().to_vec())
}
pub(super) fn set_header(headers: &mut HeaderMap, name: &str, value: &str) -> anyhow::Result<()> {
    let name = http::header::HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| anyhow::anyhow!("invalid outbound header"))?;
    let mut value = http::header::HeaderValue::from_str(value)
        .map_err(|_| anyhow::anyhow!("invalid outbound credential value"))?;
    value.set_sensitive(true);
    headers.insert(name, value);
    Ok(())
}
