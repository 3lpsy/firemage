use crate::Runtime;
use firemage_wire::{EgressStatus, EgressTunnelStatus, NetworkPolicy, NetworkSpec, VmSpec};

impl Runtime {
    /// Effective proxy and tunnel routes of one VM, with the interception CA fingerprint.
    pub async fn egress_status(&self, owner: &str, id: &str) -> anyhow::Result<EgressStatus> {
        let _catalog = self.lock("egress-catalog").await;
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let configured = self.configured_egress(owner, &spec).await?;
        let policy = self
            .effective_egress(owner, &spec)
            .await
            .unwrap_or_else(|_| configured.clone());
        let mut routes = std::collections::BTreeMap::new();
        if let Some(configured) = &configured {
            for id in configured.proxy_references() {
                let row = firemage_queries::upstream_proxy(&self.db, owner, id).await?;
                routes.insert(id.to_owned(), row.alias);
            }
        }
        let network = match &spec.network {
            Some(net) => {
                let row = firemage_queries::network(&self.db, owner, &net.network).await?;
                Some(serde_json::from_str::<NetworkSpec>(&row.spec)?)
            }
            None => None,
        };
        let gateways = network
            .as_ref()
            .map(NetworkSpec::gateways)
            .unwrap_or_default();
        let gateway = gateways.first().copied();
        let restricted_network = network
            .as_ref()
            .is_some_and(|network| matches!(network.policy, NetworkPolicy::FiremageOnly));
        let http = policy.as_ref().and_then(|policy| policy.http.as_ref());
        let proxy_url = gateway.zip(http).map(|(gateway, http)| {
            format!("http://{}", std::net::SocketAddr::new(gateway, http.port))
        });
        let tunnels = policy
            .as_ref()
            .map(|policy| {
                policy
                    .tunnels
                    .iter()
                    .enumerate()
                    .map(|(index, tunnel)| EgressTunnelStatus {
                        upstream: route_status(
                            configured
                                .as_ref()
                                .and_then(|p| p.tunnels.get(index))
                                .and_then(|t| t.upstream.as_ref()),
                            configured
                                .as_ref()
                                .and_then(|p| p.tunnels.get(index))
                                .and_then(|t| t.connection.as_ref()),
                            tunnel.upstream.as_ref(),
                            &routes,
                            tunnel.origin.clone(),
                        ),
                        name: tunnel.name.clone(),
                        listen_port: tunnel.listen_port,
                        target_host: match &tunnel.destination {
                            firemage_wire::TunnelDestination::Tcp { host, .. } => {
                                Some(host.clone())
                            }
                            _ => None,
                        },
                        target_port: match &tunnel.destination {
                            firemage_wire::TunnelDestination::Tcp { port, .. } => Some(*port),
                            _ => None,
                        },
                        target_unix: match &tunnel.destination {
                            firemage_wire::TunnelDestination::Unix { grant } => Some(grant.clone()),
                            _ => None,
                        },
                        socket_status: match &tunnel.destination {
                            firemage_wire::TunnelDestination::Unix { grant } => {
                                Some(self.unix_grant_status(owner, grant).into())
                            }
                            _ => None,
                        },
                        endpoint: gateway.map(|ip| {
                            std::net::SocketAddr::new(ip, tunnel.listen_port).to_string()
                        }),
                        endpoints: gateways
                            .iter()
                            .map(|ip| {
                                std::net::SocketAddr::new(*ip, tunnel.listen_port).to_string()
                            })
                            .collect(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ca_fingerprint = if http.is_some() {
            Some(self.egress().await?.ca_fingerprint())
        } else {
            None
        };
        let applied = match self.egress.get() {
            Some(manager) => manager.applied_policy(id).await,
            None => None,
        };
        let (connections, associations, hold) = match self.egress.get() {
            Some(manager) => {
                let (connections, associations) = manager.socks_counts(id).await;
                (
                    connections,
                    associations,
                    manager.socks_udp_startup_hold_secs(),
                )
            }
            None => (0, 0, 120),
        };
        let socks = policy
            .as_ref()
            .and_then(|policy| policy.socks_listener.as_ref())
            .map(|listener| firemage_wire::SocksStatus {
                configured: listener.clone(),
                endpoints: gateways
                    .iter()
                    .map(|gateway| {
                        format!(
                            "socks5h://{}",
                            std::net::SocketAddr::new(*gateway, listener.port)
                        )
                    })
                    .collect(),
                tcp_enabled: policy.as_ref().is_some_and(|policy| {
                    policy.is_socks_transport_enabled(firemage_wire::SocksTransport::Tcp)
                }),
                udp_enabled: policy.as_ref().is_some_and(|policy| {
                    policy.is_socks_transport_enabled(firemage_wire::SocksTransport::Udp)
                }),
                active_connections: connections,
                active_associations: associations,
                udp_startup_hold_secs: hold,
                rules: configured
                    .as_ref()
                    .map(|policy| policy.socks.clone())
                    .unwrap_or_default(),
                routes: policy
                    .as_ref()
                    .map(|policy| {
                        policy
                            .socks
                            .iter()
                            .enumerate()
                            .map(|(index, rule)| {
                                route_status(
                                    None,
                                    configured
                                        .as_ref()
                                        .and_then(|policy| policy.socks.get(index))
                                        .and_then(|rule| rule.connection.as_ref()),
                                    rule.upstream.as_ref(),
                                    &routes,
                                    rule.origin.clone(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        Ok(EgressStatus {
            socks,
            desired_generation: policy.as_ref().map(generation).transpose()?,
            applied_generation: applied.as_ref().map(generation).transpose()?,
            enabled: policy.is_some(),
            active: self.is_egress_active(id).await,
            restricted_network,
            gateway,
            proxy_endpoints: http
                .map(|http| {
                    gateways
                        .iter()
                        .map(|ip| format!("http://{}", std::net::SocketAddr::new(*ip, http.port)))
                        .collect()
                })
                .unwrap_or_default(),
            gateways,
            proxy_url,
            http_rules: configured
                .as_ref()
                .and_then(|p| p.http.as_ref())
                .map(|http| {
                    let mut rules = http.rules.clone();
                    for rule in &mut rules {
                        if let Some(resolved) = &mut rule.resolved {
                            resolved.ca_pem = None;
                        }
                        if matches!(
                            rule.upstream,
                            Some(firemage_wire::UpstreamRoute::Inline { .. })
                        ) {
                            rule.upstream = None;
                        }
                    }
                    rules
                }),
            http_routes: http
                .map(|http| {
                    http.rules
                        .iter()
                        .enumerate()
                        .map(|(index, rule)| {
                            route_status(
                                configured
                                    .as_ref()
                                    .and_then(|p| p.http.as_ref())
                                    .and_then(|p| p.rules.get(index))
                                    .and_then(|r| r.upstream.as_ref()),
                                configured
                                    .as_ref()
                                    .and_then(|p| p.http.as_ref())
                                    .and_then(|p| p.rules.get(index))
                                    .and_then(|r| r.connection.as_ref()),
                                rule.upstream.as_ref(),
                                &routes,
                                rule.resolved
                                    .as_ref()
                                    .map(|resolved| resolved.origin.clone()),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            tunnels,
            ca_url: "/v1/egress/ca".into(),
            ca_fingerprint,
        })
    }
}

fn route_status(
    configured: Option<&firemage_wire::UpstreamRoute>,
    connection: Option<&firemage_wire::OutboundConnection>,
    effective: Option<&firemage_wire::UpstreamRoute>,
    aliases: &std::collections::BTreeMap<String, String>,
    origin: Option<firemage_wire::RuleOrigin>,
) -> firemage_wire::EgressRouteStatus {
    use firemage_wire::UpstreamRoute;
    let proxy_id = connection
        .and_then(|connection| match &connection.route {
            firemage_wire::OutboundRoute::Proxy { proxy } => Some(proxy.clone()),
            _ => None,
        })
        .or_else(|| match configured {
            Some(UpstreamRoute::Proxy { proxy }) => Some(proxy.clone()),
            _ => None,
        });
    let mode = match effective {
        Some(UpstreamRoute::Inline { .. }) => "proxy",
        Some(UpstreamRoute::Direct) => "direct",
        _ => "none",
    };
    firemage_wire::EgressRouteStatus {
        origin,
        mode: mode.into(),
        proxy_alias: proxy_id.as_ref().and_then(|id| aliases.get(id)).cloned(),
        proxy_id,
        url: match effective {
            Some(UpstreamRoute::Inline { proxy }) => Some(proxy.url.clone()),
            _ => None,
        },
    }
}

fn generation(
    policy: &firemage_wire::EgressPolicy,
) -> anyhow::Result<firemage_wire::EgressGeneration> {
    use sha2::{Digest, Sha256};
    Ok(firemage_wire::EgressGeneration {
        digest: format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                policy,
                &policy.sources,
                policy
                    .upstream_routes()
                    .flatten()
                    .filter_map(|route| match route {
                        firemage_wire::UpstreamRoute::Inline { proxy } => Some((
                            &proxy.ca_secret,
                            &proxy.delegated_dns_hosts,
                            proxy.udp.as_ref().map(|udp| &udp.approved_relays)
                        )),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                &policy.socks_listener,
                policy
                    .socks
                    .iter()
                    .map(|rule| (&rule.origin, &rule.upstream))
                    .collect::<Vec<_>>(),
                policy
                    .http
                    .iter()
                    .flat_map(|http| &http.rules)
                    .map(|rule| &rule.resolved)
                    .collect::<Vec<_>>()
            ))?)
        ),
        policies: policy.sources.clone(),
    })
}
