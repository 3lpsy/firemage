use super::Server;
use clap::Args;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Args, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Client {
    /// May carry a literal proxy username; never echoed in errors or `--help`.
    #[arg(long, env = "FIREMAGE_CLIENT_UPSTREAM", global = true, hide_env_values = true, value_parser = crate::unechoed::Unechoed(parse_client_upstream))]
    pub upstream: Option<firemage_wire::UpstreamProxy>,
    #[arg(long, env = "FIREMAGE_CLIENT_UPSTREAM_SECRETS", global = true)]
    pub upstream_secrets: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_CLIENT_OIDC", global = true, hide_env_values = true, value_parser = crate::unechoed::Unechoed(crate::client_oidc::parse))]
    pub client_oidc: Option<crate::ClientOidc>,
    #[arg(long, env = "FIREMAGE_PASSWORD_STDIN", global = true, num_args = 0..=1, default_missing_value = "true")]
    pub password_stdin: Option<bool>,
    /// Its id differs from the flag: subcommands have their own `username` arguments.
    #[arg(
        id = "login_username",
        long = "username",
        value_name = "USERNAME",
        env = "FIREMAGE_USERNAME",
        global = true
    )]
    pub username: Option<String>,
    #[arg(long, env = "FIREMAGE_OIDC", global = true, num_args = 0..=1, default_missing_value = "true")]
    pub oidc: Option<bool>,
    #[arg(long, env = "FIREMAGE_CA_CERT", global = true)]
    pub ca_cert: Option<PathBuf>,
    /// Its id differs from the flag: subcommands have their own `url` arguments.
    #[arg(
        id = "server_url",
        long = "url",
        value_name = "URL",
        env = "FIREMAGE_URL",
        global = true
    )]
    pub url: Option<String>,
    #[arg(long, env = "FIREMAGE_CLIENT_SOCKET", global = true)]
    pub client_socket: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_AUTH_TOKEN_PATH", global = true)]
    pub auth_token_path: Option<PathBuf>,
    #[arg(
        long,
        env = "FIREMAGE_AUTHTOKEN",
        global = true,
        hide_env_values = true
    )]
    #[serde(skip_serializing)]
    pub authtoken: Option<crate::Secret<String>>,
    #[arg(long, env = "FIREMAGE_APITOKEN", global = true, hide_env_values = true)]
    #[serde(skip_serializing)]
    pub apitoken: Option<crate::Secret<String>>,
}
impl Client {
    pub fn merge(self, file: Self) -> Self {
        Self {
            upstream: self.upstream.or(file.upstream),
            upstream_secrets: self.upstream_secrets.or(file.upstream_secrets),
            client_oidc: self.client_oidc.or(file.client_oidc),
            password_stdin: self.password_stdin.or(file.password_stdin),
            username: self.username.or(file.username),
            oidc: self.oidc.or(file.oidc),
            ca_cert: self.ca_cert.or(file.ca_cert),
            url: self.url.or(file.url),
            client_socket: self.client_socket.or(file.client_socket),
            auth_token_path: self.auth_token_path.or(file.auth_token_path),
            authtoken: self.authtoken.or(file.authtoken),
            apitoken: self.apitoken.or(file.apitoken),
        }
    }
}
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: Server,
    pub client: Client,
}

fn parse_client_upstream(value: &str) -> Result<firemage_wire::UpstreamProxy, String> {
    let proxy: firemage_wire::UpstreamProxy = toml::from_str(value)
        .map_err(|_| "client upstream requires TOML proxy fields".to_owned())?;
    proxy.validate().map_err(|error| error.to_string())?;
    Ok(proxy)
}
