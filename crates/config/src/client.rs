use super::{ProfileName, Profiles, Server};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Client {
    /// May carry a literal proxy username; never echoed in errors or `--help`.
    pub upstream: Option<firemage_wire::UpstreamProxy>,
    pub upstream_secrets: Option<PathBuf>,
    pub client_oidc: Option<crate::ClientOidc>,
    pub password_stdin: Option<bool>,
    pub username: Option<String>,
    pub oidc: Option<bool>,
    pub ca_cert: Option<PathBuf>,
    pub url: Option<String>,
    pub client_socket: Option<PathBuf>,
    pub auth_token_path: Option<PathBuf>,
    #[serde(skip_serializing)]
    pub authtoken: Option<crate::Secret<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apitoken: Option<crate::Secret<String>>,
    #[serde(rename = "default", skip_serializing_if = "Option::is_none")]
    pub default_profile: Option<ProfileName>,
    #[serde(skip_serializing_if = "Profiles::is_absent_for_serializing")]
    pub profiles: Profiles,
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
            default_profile: file.default_profile,
            profiles: file.profiles,
        }
    }
}
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: Server,
    pub client: Client,
}
