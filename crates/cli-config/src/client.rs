use std::path::PathBuf;

#[derive(clap::Args, Debug, Clone, Default)]
pub struct ClientArgs {
    /// May carry a literal proxy username; never echoed in errors or `--help`.
    #[arg(long, env = "FIREMAGE_CLIENT_UPSTREAM", global = true, hide_env_values = true, value_parser = crate::unechoed::Unechoed(crate::parsers::client_upstream))]
    pub upstream: Option<firemage_wire::UpstreamProxy>,
    #[arg(long, env = "FIREMAGE_CLIENT_UPSTREAM_SECRETS", global = true)]
    pub upstream_secrets: Option<PathBuf>,
    #[arg(long, env = "FIREMAGE_CLIENT_OIDC", global = true, hide_env_values = true, value_parser = crate::unechoed::Unechoed(crate::parsers::client_oidc))]
    pub client_oidc: Option<firemage_config::ClientOidc>,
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
    pub authtoken: Option<firemage_config::Secret<String>>,
    #[arg(long, env = "FIREMAGE_APITOKEN", global = true, hide_env_values = true)]
    pub apitoken: Option<firemage_config::Secret<String>>,
}

impl ClientArgs {
    pub fn into_settings(self) -> firemage_config::Client {
        firemage_config::Client {
            upstream: self.upstream,
            upstream_secrets: self.upstream_secrets,
            client_oidc: self.client_oidc,
            password_stdin: self.password_stdin,
            username: self.username,
            oidc: self.oidc,
            ca_cert: self.ca_cert,
            url: self.url,
            client_socket: self.client_socket,
            auth_token_path: self.auth_token_path,
            authtoken: self.authtoken,
            apitoken: self.apitoken,
            ..Default::default()
        }
    }
}
