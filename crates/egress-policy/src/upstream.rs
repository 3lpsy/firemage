use crate::{EgressPolicy, RuleAction, UpstreamProxy};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum UpstreamRoute {
    Default,
    Direct,
    Proxy { proxy: String },
    Inline { proxy: UpstreamProxy },
}

impl<'de> Deserialize<'de> for UpstreamRoute {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        // Struct variants reject extra fields; serde unit variants otherwise ignore them.
        #[derive(Deserialize)]
        #[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
        enum Input {
            Default {},
            Direct {},
            Proxy { proxy: String },
            Inline { proxy: UpstreamProxy },
        }
        Ok(match Input::deserialize(deserializer)? {
            Input::Default {} => Self::Default,
            Input::Direct {} => Self::Direct,
            Input::Proxy { proxy } => Self::Proxy { proxy },
            Input::Inline { proxy } => Self::Inline { proxy },
        })
    }
}

impl UpstreamRoute {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Proxy { proxy } => firemage_errors::ensure_valid!(
                !proxy.is_empty()
                    && proxy.len() <= 128
                    && proxy.trim() == proxy
                    && !proxy.chars().any(char::is_control),
                "invalid upstream proxy reference"
            ),
            Self::Inline { proxy } => proxy.validate()?,
            Self::Default | Self::Direct => {}
        }
        Ok(())
    }

    /// Only runtime-resolved routes may reach a connection attempt.
    pub fn resolved_proxy(&self) -> Result<Option<&UpstreamProxy>> {
        match self {
            Self::Direct => Ok(None),
            Self::Inline { proxy } => Ok(Some(proxy)),
            _ => Err(firemage_errors::invalid!(
                "upstream route must be resolved before registering egress"
            )),
        }
    }
}

impl EgressPolicy {
    pub fn upstream_routes(&self) -> impl Iterator<Item = &Option<UpstreamRoute>> {
        self.http
            .iter()
            .flat_map(|http| &http.rules)
            .map(|rule| &rule.upstream)
            .chain(self.tunnels.iter().map(|tunnel| &tunnel.upstream))
            .chain(
                self.socks
                    .iter()
                    .filter(|rule| rule.action == RuleAction::Allow)
                    .map(|rule| &rule.upstream),
            )
    }

    pub fn upstream_routes_mut(&mut self) -> impl Iterator<Item = &mut Option<UpstreamRoute>> {
        self.http
            .iter_mut()
            .flat_map(|http| &mut http.rules)
            .map(|rule| &mut rule.upstream)
            .chain(self.tunnels.iter_mut().map(|tunnel| &mut tunnel.upstream))
            .chain(
                self.socks
                    .iter_mut()
                    .filter(|rule| rule.action == RuleAction::Allow)
                    .map(|rule| &mut rule.upstream),
            )
    }

    pub fn proxy_references(&self) -> BTreeSet<&str> {
        self.upstream_routes()
            .flatten()
            .filter_map(|route| match route {
                UpstreamRoute::Proxy { proxy } => Some(proxy.as_str()),
                _ => None,
            })
            .chain(
                self.http
                    .iter()
                    .flat_map(|http| &http.rules)
                    .filter_map(|rule| rule.connection.as_ref())
                    .chain(
                        self.tunnels
                            .iter()
                            .filter_map(|tunnel| tunnel.connection.as_ref()),
                    )
                    .chain(
                        self.socks
                            .iter()
                            .filter_map(|rule| rule.connection.as_ref()),
                    )
                    .filter_map(|connection| match &connection.route {
                        firemage_outbound_types::OutboundRoute::Proxy { proxy } => {
                            Some(proxy.as_str())
                        }
                        _ => None,
                    }),
            )
            .collect()
    }

    pub fn map_proxy_references(
        &mut self,
        mut map: impl FnMut(&str) -> Result<String>,
    ) -> Result<()> {
        for route in self.upstream_routes_mut().flatten() {
            if let UpstreamRoute::Proxy { proxy } = route {
                *proxy = map(proxy)?;
            }
        }
        for connection in self
            .http
            .iter_mut()
            .flat_map(|http| &mut http.rules)
            .filter_map(|rule| rule.connection.as_mut())
            .chain(
                self.tunnels
                    .iter_mut()
                    .filter_map(|tunnel| tunnel.connection.as_mut()),
            )
            .chain(
                self.socks
                    .iter_mut()
                    .filter_map(|rule| rule.connection.as_mut()),
            )
        {
            if let firemage_outbound_types::OutboundRoute::Proxy { proxy } = &mut connection.route {
                *proxy = map(proxy)?;
            }
        }
        Ok(())
    }

    pub fn ensure_no_inline_upstreams(&self) -> Result<()> {
        firemage_errors::ensure_valid!(
            !self
                .upstream_routes()
                .flatten()
                .any(|route| matches!(route, UpstreamRoute::Inline { .. })),
            "catalog policies must select reusable upstream proxies"
        );
        Ok(())
    }

    pub fn ensure_resolved_upstreams(&self) -> Result<()> {
        let routes = self
            .http
            .iter()
            .flat_map(|http| &http.rules)
            .filter(|rule| rule.action == RuleAction::Allow)
            .map(|rule| &rule.upstream)
            .chain(self.tunnels.iter().map(|tunnel| &tunnel.upstream))
            .chain(
                self.socks
                    .iter()
                    .filter(|rule| rule.action == RuleAction::Allow)
                    .map(|rule| &rule.upstream),
            );
        for route in routes {
            route
                .as_ref()
                .ok_or_else(|| {
                    firemage_errors::invalid!(
                        "upstream route must be resolved before registering egress"
                    )
                })?
                .resolved_proxy()?;
        }
        Ok(())
    }
}
