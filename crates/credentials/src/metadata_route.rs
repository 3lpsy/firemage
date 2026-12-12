use crate::MetadataProfile;
use firemage_request_signing::{ResolutionStamp, ResolvedSecrets, SecretResolver};

pub struct MetadataRoute {
    pub policy: firemage_outbound::ClientPolicy,
    pub stamp: ResolutionStamp,
}
#[async_trait::async_trait]
pub trait MetadataRouteResolver: Send + Sync {
    async fn resolve(&self, profile: &MetadataProfile) -> anyhow::Result<MetadataRoute>;
}

pub(crate) struct MetadataRequest<'a> {
    policy: firemage_outbound::ClientPolicy,
    target: firemage_outbound::transport::Target,
    captured: ResolvedSecrets,
    resolver: &'a dyn SecretResolver,
}
impl<'a> MetadataRequest<'a> {
    pub async fn new(
        profile: &MetadataProfile,
        route: Option<&dyn MetadataRouteResolver>,
        resolver: &'a dyn SecretResolver,
    ) -> anyhow::Result<Self> {
        profile
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        let mut route = match &profile.connection.route {
            firemage_credentials_types::OutboundRoute::Direct => MetadataRoute {
                policy: firemage_outbound::ClientPolicy::default(),
                stamp: ResolutionStamp {
                    is_cacheable: true,
                    dependencies: Vec::new(),
                    expires_at: None,
                },
            },
            firemage_credentials_types::OutboundRoute::Proxy { .. } => {
                route
                    .ok_or_else(|| {
                        firemage_errors::invalid!(
                            "metadata proxy route requires host authorization"
                        )
                    })?
                    .resolve(profile)
                    .await?
            }
        };
        if matches!(
            profile.connection.route,
            firemage_credentials_types::OutboundRoute::Proxy { .. }
        ) {
            if !(route.policy.proxy.is_some()) {
                return Err(firemage_errors::unavailable!(
                    "metadata proxy route is unavailable"
                ));
            };
            route.policy.require_proxy = true;
        }
        route.policy.timeout = std::time::Duration::from_secs(5);
        let names = route
            .policy
            .proxy
            .iter()
            .flat_map(|proxy| {
                proxy
                    .username
                    .iter()
                    .chain(proxy.password.iter())
                    .filter_map(|source| source.secret_name())
                    .chain(proxy.ca_secret.as_deref())
            })
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut captured = resolver.resolve_batch(&names).await?;
        captured.stamp.merge(&route.stamp)?;
        let url = url_from_profile(profile)?;
        let ip: std::net::IpAddr = url
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("metadata address missing"))?
            .trim_matches(['[', ']'])
            .parse()?;
        let target = firemage_outbound::transport::Target::Address(std::net::SocketAddr::new(
            ip,
            url.port_or_known_default().unwrap_or(80),
        ));
        Ok(Self {
            policy: route.policy,
            target,
            captured,
            resolver,
        })
    }
    pub fn stamp(&self) -> ResolutionStamp {
        self.captured.stamp.clone()
    }
    async fn ensure_current(&self) -> anyhow::Result<()> {
        if !self.captured.stamp.dependencies.is_empty() {
            self.resolver.ensure_current(&self.captured.stamp).await?;
        }
        Ok(())
    }
    pub async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> anyhow::Result<reqwest::Response> {
        self.ensure_current().await?;
        let request = request.build()?;
        let pending = firemage_outbound::send_target(
            request,
            &self.target,
            &self.policy,
            &self.captured,
            None,
            65536,
        );
        tokio::pin!(pending);
        let mut checks = tokio::time::interval(std::time::Duration::from_millis(500));
        let response = loop {
            tokio::select! {
                result = &mut pending => break result?,
                _ = checks.tick() => self.ensure_current().await?,
            }
        };
        self.ensure_current().await?;
        Ok(response)
    }
}
fn url_from_profile(profile: &MetadataProfile) -> anyhow::Result<reqwest::Url> {
    Ok(reqwest::Url::parse(&profile.endpoint)?)
}
