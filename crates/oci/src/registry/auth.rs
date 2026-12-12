use super::{Registry, download::read_bounded};
use crate::{RegistryCredentials, options::https_url};
use firemage_errors::ExpectedContext;
use firemage_trace_context::{Operation, note_peer, note_status, operation_result};
use reqwest::header::{self, HeaderMap, HeaderValue};
use serde::Deserialize;

#[derive(Deserialize)]
struct Token {
    token: Option<String>,
    access_token: Option<String>,
}

pub(super) fn bearer(token: &str) -> anyhow::Result<HeaderValue> {
    if !(!token.is_empty() && token.len() <= 16384 && token.bytes().all(|b| b.is_ascii_graphic())) {
        return Err(firemage_errors::upstream!("invalid registry token"));
    };
    let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| firemage_errors::upstream!("invalid registry token"))?;
    value.set_sensitive(true);
    Ok(value)
}

/// Docker Hub references resolve to any of these hosts, all served by `auth.docker.io`.
pub(super) fn is_docker_hub(registry: &str) -> bool {
    matches!(
        registry,
        "docker.io" | "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com"
    )
}

impl Registry {
    pub(super) async fn authenticate(&mut self, headers: &HeaderMap) -> anyhow::Result<()> {
        if !(!matches!(self.options.credentials, RegistryCredentials::Bearer { .. })) {
            return Err(firemage_errors::upstream!(
                "registry rejected the configured bearer token"
            ));
        };
        let mut challenges = Vec::new();
        for value in headers.get_all(header::WWW_AUTHENTICATE) {
            let value = value.to_str().expected(
                firemage_errors::Kind::Upstream,
                "invalid registry authentication challenge",
            )?;
            if !(value.len() <= 16384) {
                return Err(firemage_errors::upstream!(
                    "registry authentication challenge is too large"
                ));
            };
            challenges.extend(http_auth::parse_challenges(value).map_err(|_| {
                firemage_errors::upstream!("invalid registry authentication challenge")
            })?);
        }
        if let Some(challenge) = challenges
            .iter()
            .find(|c| c.scheme.eq_ignore_ascii_case("bearer"))
        {
            let parameter = |name: &str| -> anyhow::Result<Option<String>> {
                let values: Vec<_> = challenge
                    .params
                    .iter()
                    .filter(|(key, _)| key.eq_ignore_ascii_case(name))
                    .collect();
                if !(values.len() <= 1) {
                    return Err(firemage_errors::upstream!(
                        "duplicate registry authentication parameter"
                    ));
                };
                Ok(values.first().map(|(_, value)| value.to_unescaped()))
            };
            let realm = https_url(&parameter("realm")?.expected(
                firemage_errors::Kind::Upstream,
                "registry bearer challenge has no realm",
            )?)?;
            if !(realm.query().is_none()) {
                return Err(firemage_errors::upstream!(
                    "registry token realm must not contain a query"
                ));
            };
            let explicitly_trusted = self
                .options
                .token_realm
                .as_deref()
                .map(https_url)
                .transpose()?
                .is_some_and(|trusted| trusted == realm);
            let docker_hub = is_docker_hub(self.reference.resolve_registry())
                && realm.as_str() == "https://auth.docker.io/token";
            let same_origin = realm.origin() == self.origin.origin();
            if !(same_origin || explicitly_trusted || docker_hub) {
                return Err(firemage_errors::upstream!(
                    "registry token realm is on another origin; configure registry.token_realm to trust it"
                ));
            };
            // Literal IPs never reach the resolver, so the download policy is checked here too.
            self.options.ensure_destination(&realm)?;
            let mut request = self.client.get(realm.clone()).query(&[(
                "scope",
                format!("repository:{}:pull", self.reference.repository()),
            )]);
            if let Some(service) = parameter("service")? {
                if !(service.len() <= 2048) {
                    return Err(firemage_errors::upstream!(
                        "registry token service is too long"
                    ));
                };
                request = request.query(&[("service", service)]);
            }
            if let RegistryCredentials::Basic { username, password } = &self.options.credentials {
                request = request.basic_auth(username, Some(password));
            }
            let request = request.build()?;
            let bytes = operation_result(Operation::RegistryAuth, async {
                if let Some(host) = realm.host_str() {
                    note_peer(host, Some(realm.path()));
                }
                let response = self
                    .options
                    .execute(&self.client, request)
                    .await
                    .map_err(|_| {
                        firemage_errors::upstream!("registry authentication connection failed")
                    })?;
                note_status(response.status().as_u16());
                if !(response.status().is_success()) {
                    return Err(firemage_errors::upstream!(
                        "registry authentication failed with HTTP {}",
                        response.status().as_u16()
                    ));
                };
                read_bounded(response, 65536).await
            })
            .await?;
            let token: Token = serde_json::from_slice(&bytes).map_err(|_| {
                firemage_errors::upstream!("invalid registry authentication response")
            })?;
            let token = token
                .token
                .filter(|t| !t.is_empty())
                .or(token.access_token)
                .expected(
                    firemage_errors::Kind::Upstream,
                    "registry authentication response has no token",
                )?;
            self.authorization = Some(bearer(&token)?);
        } else if challenges
            .iter()
            .any(|c| c.scheme.eq_ignore_ascii_case("basic"))
        {
            let RegistryCredentials::Basic { username, password } = &self.options.credentials
            else {
                return Err(firemage_errors::upstream!(
                    "registry requires username/password credentials"
                ));
            };
            let request = self
                .client
                .get(self.origin.clone())
                .basic_auth(username, Some(password))
                .build()?;
            self.authorization = request.headers().get(header::AUTHORIZATION).cloned();
        } else {
            return Err(firemage_errors::upstream!(
                "registry authentication challenge is missing or unsupported"
            ));
        }
        Ok(())
    }
}
