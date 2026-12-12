use crate::{Capabilities, StorageGrant};
use firemage_credentials::Resolver;
use firemage_request_signing::SecretResolver;
use reqwest::{Method, Response, header::HeaderMap};
use std::{collections::BTreeMap, sync::Arc};

#[async_trait::async_trait]
pub trait RequestAuthorizer: Send + Sync {
    async fn ensure_authorized(&self) -> anyhow::Result<()>;
    async fn routed_client(&self) -> anyhow::Result<Option<firemage_outbound::RoutedClient>> {
        Ok(None)
    }
    /// Cached revocation only; this check must never perform IO or wait on a lock.
    fn is_revoked(&self) -> bool {
        false
    }
}

pub struct S3Storage {
    pub(crate) grant: StorageGrant,
    routing: firemage_outbound::ClientPolicy,
    is_explicit: bool,
    resolver: Arc<Resolver>,
    secrets: Arc<dyn SecretResolver>,
    pub(crate) capabilities: Capabilities,
    pub(crate) authorizer: Option<Arc<dyn RequestAuthorizer>>,
    pub(crate) cache: std::sync::Mutex<crate::cache::ScanCache>,
    pub(crate) scan_lock: tokio::sync::Mutex<()>,
    pub(crate) filters: firemage_mount_sync::FilterRules,
    pub(crate) transfer_rate: firemage_mount_sync::RateLimiter,
    pub(crate) metadata_writes: std::sync::atomic::AtomicUsize,
}
impl S3Storage {
    pub async fn new(
        grant: StorageGrant,
        mut routing: firemage_outbound::ClientPolicy,
        resolver: Arc<Resolver>,
        secrets: Arc<dyn SecretResolver>,
    ) -> anyhow::Result<Self> {
        grant.ensure_valid()?;
        let endpoint = url::Url::parse(&grant.endpoint)?;
        let host = endpoint
            .host_str()
            .ok_or_else(|| firemage_errors::invalid!("invalid object host"))?
            .trim_matches(['[', ']']);
        let port = endpoint
            .port_or_known_default()
            .ok_or_else(|| firemage_errors::invalid!("invalid object port"))?;
        let addresses = tokio::net::lookup_host((host, port))
            .await
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::InvalidInput | std::io::ErrorKind::PermissionDenied => {
                    firemage_errors::upstream!("object endpoint lookup failed")
                }
                _ => crate::SourceUnavailable.into(),
            })?
            .collect::<Vec<_>>();
        firemage_errors::ensure_valid!(
            !addresses.is_empty()
                && addresses.iter().all(|a| !is_metadata(a.ip())
                    && (grant.allow_private || firemage_outbound::is_public_destination(a.ip()))),
            "private object endpoint requires host authorization"
        );
        routing.resolved.insert(host.to_owned(), addresses);
        firemage_errors::ensure_valid!(
            !routing.require_proxy || routing.proxy.is_some(),
            "an upstream proxy is required"
        );
        Self::create(grant, routing, resolver, secrets)
    }
    /// Explicit routes resolve and authorize each operation through the broker.
    pub fn new_routed(
        grant: StorageGrant,
        resolver: Arc<Resolver>,
        secrets: Arc<dyn SecretResolver>,
        authorizer: Arc<dyn RequestAuthorizer>,
    ) -> anyhow::Result<Self> {
        grant.ensure_valid()?;
        let mut storage =
            Self::create(grant, Default::default(), resolver, secrets)?.with_authorizer(authorizer);
        storage.is_explicit = true;
        Ok(storage)
    }
    fn create(
        grant: StorageGrant,
        routing: firemage_outbound::ClientPolicy,
        resolver: Arc<Resolver>,
        secrets: Arc<dyn SecretResolver>,
    ) -> anyhow::Result<Self> {
        let filters = firemage_mount_sync::FilterRules::new(&grant.include, &grant.ignore)?;
        let transfer_rate =
            firemage_mount_sync::RateLimiter::new(grant.limits.max_bytes_per_second)?;
        Ok(Self {
            grant,
            routing,
            is_explicit: false,
            resolver,
            secrets,
            capabilities: Capabilities::default(),
            authorizer: None,
            cache: Default::default(),
            scan_lock: Default::default(),
            filters,
            metadata_writes: Default::default(),
            transfer_rate,
        })
    }
    pub fn with_authorizer(mut self, authorizer: Arc<dyn RequestAuthorizer>) -> Self {
        self.authorizer = Some(authorizer);
        self
    }
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }
    pub fn grant(&self) -> &StorageGrant {
        &self.grant
    }
    pub(crate) async fn send_untraced(
        &self,
        method: Method,
        key: &str,
        query: &[(&str, &str)],
        mut headers: HeaderMap,
        body: Vec<u8>,
    ) -> anyhow::Result<Response> {
        self.ensure_authorized().await?;
        let mut url = self.grant.url(key)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        let resolved = self
            .resolver
            .resolve_with_stamp(&self.grant.provider, self.secrets.as_ref())
            .await?;
        let credentials = resolved.credentials;
        credentials.ensure_valid()?;
        firemage_request_signing::apply(
            &credentials,
            &BTreeMap::new(),
            Some(&credentials.signing(&self.grant.region)),
            method.as_str(),
            url.as_str(),
            &mut headers,
            &body,
        )
        .await?;
        self.ensure_authorized().await?;
        if let Some(authorizer) = &self.authorizer
            && let Some(mut client) = authorizer.routed_client().await?
        {
            if let Some(stamp) = resolved.stamp {
                if let Some(expires) = stamp.expires_at {
                    client = client.with_deadline(tokio::time::Instant::from_std(expires));
                }
                client = client.with_authorizer(Arc::new(
                    crate::credential_authorization::CredentialAuthorization {
                        secrets: self.secrets.clone(),
                        stamp,
                    },
                ));
            }
            let mut request = reqwest::Request::new(method, url);
            *request.headers_mut() = headers;
            *request.body_mut() = Some(body.into());
            return client
                .execute(request)
                .await
                .map_err(crate::availability::request_error);
        }
        if !(!self.is_explicit) {
            return Err(firemage_errors::unavailable!(
                "explicit storage route is unavailable"
            ));
        };
        if let Some(stamp) = &resolved.stamp
            && !stamp.dependencies.is_empty()
        {
            self.secrets.ensure_current(stamp).await?;
        }
        firemage_outbound::send_pinned(
            &url,
            method,
            headers,
            body,
            &self.routing,
            self.secrets.as_ref(),
        )
        .await
        .map_err(crate::availability::request_error)
    }
    pub(crate) async fn ensure_authorized(&self) -> anyhow::Result<()> {
        if let Some(authorizer) = &self.authorizer {
            authorizer.ensure_authorized().await?;
        }
        Ok(())
    }
    pub(crate) fn checked(response: Response) -> anyhow::Result<Response> {
        if !(response.status().is_success()) {
            return Err(firemage_errors::upstream!(
                "object storage rejected operation with HTTP {}",
                response.status().as_u16()
            ));
        };
        Ok(response)
    }
    pub(crate) async fn bounded(mut response: Response, maximum: usize) -> anyhow::Result<Vec<u8>> {
        if !(response
            .content_length()
            .is_none_or(|size| size <= maximum as u64))
        {
            return Err(firemage_errors::upstream!("object response too large"));
        };
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| firemage_errors::upstream!("object transfer failed"))?
        {
            if !(chunk.len() <= maximum - bytes.len()) {
                return Err(firemage_errors::upstream!("object response too large"));
            };
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    pub(crate) fn header(value: &str) -> anyhow::Result<reqwest::header::HeaderValue> {
        reqwest::header::HeaderValue::from_str(value)
            .map_err(|_| firemage_errors::upstream!("invalid object header"))
    }
    pub(crate) fn etag(response: &Response) -> anyhow::Result<String> {
        let tag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| firemage_errors::upstream!("object version is missing"))?;
        if !(tag.len() <= 512) {
            return Err(firemage_errors::upstream!("object version too large"));
        };
        Ok(tag.into())
    }
}

fn is_metadata(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => ip.is_link_local(),
        std::net::IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            || ip.to_string() == "fd00:ec2::254" || ip.is_unicast_link_local(),
            |ip| is_metadata(ip.into()),
        ),
    }
}
