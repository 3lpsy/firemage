mod map;
mod types;
pub use map::Profiles;
pub use types::{NamedProfile, ProfileName};

use crate::Client;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientForm {
    Empty,
    Single,
    Profiles,
    Mixed,
}

impl Client {
    pub fn form(&self) -> ClientForm {
        match (
            !self.settings_keys().is_empty(),
            self.default_profile.is_some() || self.profiles.is_present(),
        ) {
            (false, false) => ClientForm::Empty,
            (true, false) => ClientForm::Single,
            (false, true) => ClientForm::Profiles,
            (true, true) => ClientForm::Mixed,
        }
    }

    pub fn default_profile_name(&self) -> Option<&str> {
        match self.form() {
            ClientForm::Single => Some(ProfileName::DEFAULT),
            ClientForm::Profiles => self.default_profile.as_ref().map(ProfileName::as_str),
            ClientForm::Empty | ClientForm::Mixed => None,
        }
    }

    pub fn profile(&self, name: &str) -> Option<&Client> {
        match self.form() {
            ClientForm::Single if name == ProfileName::DEFAULT => Some(self),
            ClientForm::Profiles | ClientForm::Mixed => {
                self.profiles.get(name).map(NamedProfile::as_client)
            }
            _ => None,
        }
    }

    // Shared daemon files remain parseable; the CLI checks selection before making a request.
    pub fn validate_profiles(&self) -> anyhow::Result<()> {
        if self.form() == ClientForm::Mixed {
            let target = self
                .default_profile
                .as_ref()
                .filter(|name| self.profiles.contains_key(*name))
                .map_or(ProfileName::DEFAULT, ProfileName::as_str);
            anyhow::bail!(
                "[client] holds {} beside its profiles; move them into [client.profiles.{target}], or the profile they belong to",
                self.settings_keys().join(", ")
            );
        }
        if let Some(name) = &self.default_profile {
            anyhow::ensure!(
                self.profiles.contains_key(name),
                "the default server profile \"{name}\" is missing; set another with: firemage profile default NAME"
            );
        }
        Ok(())
    }

    pub fn settings_keys(&self) -> Vec<&'static str> {
        [
            ("url", self.url.is_some()),
            ("client_socket", self.client_socket.is_some()),
            ("ca_cert", self.ca_cert.is_some()),
            ("upstream", self.upstream.is_some()),
            ("upstream_secrets", self.upstream_secrets.is_some()),
            ("client_oidc", self.client_oidc.is_some()),
            ("oidc", self.oidc.is_some()),
            ("username", self.username.is_some()),
            ("password_stdin", self.password_stdin.is_some()),
            ("auth_token_path", self.auth_token_path.is_some()),
            ("authtoken", self.authtoken.is_some()),
            ("apitoken", self.apitoken.is_some()),
        ]
        .into_iter()
        .filter_map(|(key, set)| set.then_some(key))
        .collect()
    }
}
