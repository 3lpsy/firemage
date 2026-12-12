use anyhow::Context;
use clap::{ArgMatches, parser::ValueSource};
use std::collections::{BTreeMap, BTreeSet};

pub const FIELDS: [(&str, &str, &str); 12] = [
    ("server_url", "url", "FIREMAGE_URL"),
    ("client_socket", "client-socket", "FIREMAGE_CLIENT_SOCKET"),
    (
        "auth_token_path",
        "auth-token-path",
        "FIREMAGE_AUTH_TOKEN_PATH",
    ),
    ("authtoken", "authtoken", "FIREMAGE_AUTHTOKEN"),
    ("apitoken", "apitoken", "FIREMAGE_APITOKEN"),
    ("ca_cert", "ca-cert", "FIREMAGE_CA_CERT"),
    ("upstream", "upstream", "FIREMAGE_CLIENT_UPSTREAM"),
    (
        "upstream_secrets",
        "upstream-secrets",
        "FIREMAGE_CLIENT_UPSTREAM_SECRETS",
    ),
    ("client_oidc", "client-oidc", "FIREMAGE_CLIENT_OIDC"),
    ("oidc", "oidc", "FIREMAGE_OIDC"),
    ("login_username", "username", "FIREMAGE_USERNAME"),
    (
        "password_stdin",
        "password-stdin",
        "FIREMAGE_PASSWORD_STDIN",
    ),
];

#[derive(Default)]
pub struct Inputs {
    pub name: Option<String>,
    pub selection_source: Option<ValueSource>,
    pub fields: BTreeMap<&'static str, ValueSource>,
    pub environment: BTreeSet<&'static str>,
}

impl Inputs {
    pub fn from_matches(name: Option<String>, matches: &ArgMatches) -> Self {
        Self {
            name: name.filter(|name| {
                !name.is_empty()
                    || matches.value_source("server_profile") != Some(ValueSource::EnvVariable)
            }),
            selection_source: matches.value_source("server_profile"),
            fields: FIELDS
                .iter()
                .filter_map(|(id, _, _)| matches.value_source(id).map(|source| (*id, source)))
                .collect(),
            environment: FIELDS
                .iter()
                .filter_map(|(_, _, variable)| std::env::var_os(variable).map(|_| *variable))
                .collect(),
        }
    }

    pub fn ensure_local(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.selection_source != Some(ValueSource::CommandLine),
            "-s selects a server profile, but this command runs locally without one"
        );
        Ok(())
    }

    pub fn name(&self) -> anyhow::Result<Option<&str>> {
        self.name
            .as_deref()
            .map(|name| {
                firemage_config::ProfileName::new(name.to_owned())
                    .map_err(anyhow::Error::msg)
                    .context("invalid server profile selection")?;
                Ok(name)
            })
            .transpose()
    }
}
