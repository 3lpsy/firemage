use crate::Runtime;
use firemage_wire::{
    EgressPolicy, EgressPolicyInput, RuleAction, UpstreamProxy, UpstreamProxyInput, UpstreamRoute,
};

impl Runtime {
    pub(crate) async fn resolve_policy_routes(
        &self,
        owner: &str,
        policy: &mut EgressPolicy,
        replacement: Option<(&str, &UpstreamProxy)>,
    ) -> anyhow::Result<()> {
        self.prepare_policy_routes(owner, policy, replacement, true)
            .await
    }

    async fn prepare_policy_routes(
        &self,
        owner: &str,
        policy: &mut EgressPolicy,
        replacement: Option<(&str, &UpstreamProxy)>,
        resolve_values: bool,
    ) -> anyhow::Result<()> {
        policy.validate()?;
        self.resolve_unix_grants(owner, Some(policy))?;
        for tunnel in &mut policy.tunnels {
            if matches!(
                tunnel.destination,
                firemage_wire::TunnelDestination::Unix { .. }
            ) {
                tunnel.upstream = Some(UpstreamRoute::Direct);
            }
        }
        let mut proxies = std::collections::BTreeMap::new();
        for id in policy.proxy_references() {
            let row = firemage_queries::upstream_proxy(&self.db, owner, id).await?;
            let proxy = match replacement.filter(|(changed, _)| *changed == id) {
                Some((_, proxy)) => proxy.clone(),
                None if resolve_values => self.resolve_catalog_proxy(owner, &row).await?,
                None => {
                    if let Some(name) = &row.ca_secret {
                        firemage_queries::secret(&self.db, owner, name).await?;
                    }
                    serde_json::from_str(&row.spec)?
                }
            };
            proxies.insert(id.to_owned(), proxy);
        }
        let routes = policy
            .http
            .iter_mut()
            .flat_map(|http| &mut http.rules)
            .filter(|rule| rule.action == RuleAction::Allow)
            .map(|rule| (&mut rule.connection, &mut rule.upstream, &rule.allowed_ips))
            .chain(policy.tunnels.iter_mut().map(|tunnel| {
                (
                    &mut tunnel.connection,
                    &mut tunnel.upstream,
                    &tunnel.allowed_ips,
                )
            }));
        for (connection, route, allowed_ips) in routes {
            let explicit = connection.take();
            if let Some(connection) = &explicit {
                *route = Some(match &connection.route {
                    firemage_wire::OutboundRoute::Direct => UpstreamRoute::Direct,
                    firemage_wire::OutboundRoute::Proxy { proxy } => UpstreamRoute::Proxy {
                        proxy: proxy.clone(),
                    },
                });
            }
            let mut resolved = match route.take() {
                None | Some(UpstreamRoute::Default) => {
                    return Err(firemage_errors::invalid!(
                        "policy connection must explicitly select Direct or an owned proxy; migrate legacy defaults before use"
                    ));
                }
                Some(UpstreamRoute::Proxy { proxy }) => UpstreamRoute::Inline {
                    proxy: proxies
                        .get(&proxy)
                        .ok_or_else(|| anyhow::anyhow!("unresolved upstream proxy"))?
                        .clone(),
                },
                Some(route) => route,
            };
            if let UpstreamRoute::Inline { proxy } = &mut resolved {
                if let Some(connection) = explicit {
                    proxy.dns = connection.effective_dns(Some(proxy.dns))?;
                } else if !allowed_ips.is_empty() {
                    proxy.dns = firemage_wire::DestinationDns::Server;
                }
                firemage_errors::ensure_valid!(
                    allowed_ips.is_empty() || proxy.dns == firemage_wire::DestinationDns::Server,
                    "CIDR-filtered rules require server DNS"
                );
            }
            *route = Some(resolved);
        }
        for rule in policy
            .socks
            .iter_mut()
            .filter(|rule| rule.action == RuleAction::Allow)
        {
            let connection = rule.connection.as_ref().ok_or_else(|| {
                firemage_errors::invalid!("SOCKS rule requires an explicit connection")
            })?;
            rule.upstream = Some(match &connection.route {
                firemage_wire::OutboundRoute::Direct => UpstreamRoute::Direct,
                firemage_wire::OutboundRoute::Proxy { proxy: id } => {
                    let mut proxy = proxies
                        .get(id)
                        .ok_or_else(|| anyhow::anyhow!("unresolved SOCKS proxy"))?
                        .clone();
                    proxy.dns = connection.effective_dns(Some(proxy.dns))?;
                    firemage_errors::ensure_valid!(
                        rule.allowed_ips.is_empty()
                            || proxy.dns == firemage_wire::DestinationDns::Server,
                        "SOCKS destination CIDRs require server DNS"
                    );
                    if rule.transport == firemage_wire::SocksTransport::Udp {
                        firemage_errors::ensure_valid!(
                            proxy.url.starts_with("socks5://") && proxy.udp.is_some(),
                            "SOCKS UDP route requires an enabled SOCKS5 UDP upstream"
                        );
                    }
                    UpstreamRoute::Inline { proxy }
                }
            });
        }
        policy.validate()?;
        policy.ensure_resolved_upstreams()?;
        for name in policy.secret_names() {
            firemage_queries::secret(&self.db, owner, name).await?;
        }
        for route in policy.upstream_routes().flatten() {
            if let UpstreamRoute::Inline { proxy } = route
                && let Some(pem) = &proxy.ca_pem
            {
                firemage_egress_proxy::validate_ca_pem(pem)?;
            }
        }
        Ok(())
    }
    pub(crate) async fn resolve_catalog_proxy(
        &self,
        owner: &str,
        row: &firemage_orm::upstream_proxies::Model,
    ) -> anyhow::Result<UpstreamProxy> {
        anyhow::ensure!(row.owner_id == owner, "upstream proxy owner mismatch");
        let mut proxy: UpstreamProxy = serde_json::from_str(&row.spec)?;
        proxy.ca_secret = row.ca_secret.clone();
        let relay_grants = self
            .config
            .socks_udp_relay_grants
            .as_deref()
            .unwrap_or_default();
        // Both grant kinds match the owner's current username, so one read serves both.
        if !self.dns_delegations().is_empty() || (proxy.udp.is_some() && !relay_grants.is_empty()) {
            let user = firemage_queries::user(&self.db, owner).await?;
            let (owner, target) = (
                firemage_wire::OwnerRef {
                    id: &user.id,
                    username: &user.username,
                },
                firemage_wire::ProxyRef {
                    id: &row.id,
                    alias: &row.alias,
                },
            );
            proxy.delegated_dns_hosts = self.delegated_hosts_for(&owner, &target);
            if let Some(udp) = &mut proxy.udp {
                udp.approved_relays = relay_grants
                    .iter()
                    .filter(|grant| grant.is_for(&owner, &target))
                    .flat_map(|grant| grant.relays.iter().copied())
                    .collect();
                udp.approved_relays.sort();
                udp.approved_relays.dedup();
            }
        }
        proxy.validate()?;
        if let Some(pem) = &proxy.ca_pem {
            firemage_egress_proxy::validate_ca_pem(pem)?;
        }
        Ok(proxy)
    }
    pub(crate) async fn validate_policy_input(
        &self,
        owner: &str,
        input: &EgressPolicyInput,
    ) -> anyhow::Result<()> {
        input.validate()?;
        self.ensure_explicit_policy_routes(&input.policy)?;
        self.validate_policy_references(owner, &input.policy).await
    }

    pub(crate) async fn validate_policy_references(
        &self,
        owner: &str,
        input: &EgressPolicy,
    ) -> anyhow::Result<()> {
        self.credentials()
            .ensure_egress_credentials(owner, input)
            .await?;
        let mut policy = input.clone();
        self.prepare_policy_routes(owner, &mut policy, None, false)
            .await?;
        policy.validate()?;
        if let Some(pem) = policy
            .http
            .as_ref()
            .and_then(|http| http.upstream_ca_pem.as_deref())
        {
            firemage_egress_proxy::validate_ca_pem(pem)?;
        }
        Ok(())
    }
    pub(crate) async fn validate_proxy_input(
        &self,
        owner: &str,
        input: &UpstreamProxyInput,
    ) -> anyhow::Result<()> {
        input.validate()?;
        let proxy = &input.proxy;
        if let Some(name) = &input.ca_secret {
            firemage_queries::secret(&self.db, owner, name).await?;
        }
        for source in proxy.username.iter().chain(proxy.password.iter()) {
            if let Some(name) = source.secret_name() {
                firemage_queries::secret(&self.db, owner, name).await?;
            }
        }
        proxy.validate()?;
        if let Some(pem) = &proxy.ca_pem {
            firemage_egress_proxy::validate_ca_pem(pem)?;
        }
        Ok(())
    }
}
