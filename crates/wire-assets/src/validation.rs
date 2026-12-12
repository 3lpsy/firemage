use crate::{AssetSourceAuth, GitReference, GitSourceOptions};
use firemage_request_signing::{SigningConfig, ValueSource};

fn secret(name: &str) -> ValueSource {
    ValueSource::Secret {
        secret: name.into(),
        prefix: String::new(),
    }
}

impl AssetSourceAuth {
    pub fn signing(&self) -> Option<SigningConfig> {
        self.sigv4.as_ref().map(|auth| SigningConfig::AwsSigv4 {
            region: auth.region.clone(),
            service: auth.service.clone(),
            access_key: secret(&auth.access_key_secret),
            secret_key: secret(&auth.secret_key_secret),
            session_token: auth.session_token_secret.as_deref().map(secret),
        })
    }
    pub fn headers(&self) -> std::collections::BTreeMap<String, ValueSource> {
        self.headers
            .iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    ValueSource::Secret {
                        secret: value.secret.clone(),
                        prefix: value.prefix.clone(),
                    },
                )
            })
            .collect()
    }
    pub fn secret_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .headers
            .values()
            .map(|value| value.secret.clone())
            .collect();
        if let Some(auth) = &self.basic {
            names.extend([auth.username_secret.clone(), auth.password_secret.clone()]);
        }
        if let Some(auth) = &self.sigv4 {
            names.extend([
                auth.access_key_secret.clone(),
                auth.secret_key_secret.clone(),
            ]);
            names.extend(auth.session_token_secret.clone());
        }
        if let Some(auth) = &self.ssh {
            names.push(auth.private_key_secret.clone());
            names.extend(auth.passphrase_secret.clone());
        }
        names.sort();
        names.dedup();
        names
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        let signing = self.signing();
        firemage_request_signing::validate(&self.headers(), signing.as_ref())?;
        for name in self.secret_names() {
            crate::ensure_name(&name)?;
        }
        firemage_errors::ensure_valid!(
            self.basic.is_none() || self.sigv4.is_none(),
            "Basic and SigV4 authentication both set Authorization"
        );
        for name in self.headers.keys() {
            let lower = name.to_ascii_lowercase();
            firemage_errors::ensure_valid!(
                !(self.basic.is_some() && lower == "authorization"),
                "custom Authorization conflicts with Basic authentication"
            );
            firemage_errors::ensure_valid!(
                !(self.sigv4.is_some()
                    && matches!(
                        lower.as_str(),
                        "authorization"
                            | "x-amz-date"
                            | "x-amz-security-token"
                            | "x-amz-content-sha256"
                    )),
                "custom header conflicts with SigV4 authentication"
            );
        }
        if let Some(auth) = &self.ssh {
            firemage_errors::ensure_valid!(
                self.headers.is_empty() && self.basic.is_none() && self.sigv4.is_none(),
                "HTTP authentication cannot be combined with SSH authentication"
            );
            firemage_errors::ensure_valid!(
                !auth.username.is_empty()
                    && auth.username.len() <= 128
                    && !auth.username.starts_with('-')
                    && auth
                        .username
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                "invalid SSH username"
            );
            if let crate::GitHostKeyPolicy::KnownHosts { known_hosts } = &auth.host_key {
                firemage_errors::ensure_valid!(
                    !known_hosts.is_empty()
                        && known_hosts.len() <= 262144
                        && !known_hosts.contains('\0'),
                    "invalid SSH known hosts material"
                );
            }
        }
        Ok(())
    }
}

impl GitSourceOptions {
    pub fn validate(&self) -> anyhow::Result<()> {
        match &self.reference {
            GitReference::DefaultBranch => {}
            GitReference::Commit { commit } => firemage_errors::ensure_valid!(
                commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
                "Git commit must be a full 40-character commit ID"
            ),
            GitReference::Branch { name } | GitReference::Tag { name } => {
                firemage_errors::ensure_valid!(
                    !name.is_empty()
                        && name.len() <= 1024
                        && !name.starts_with('-')
                        && !name.ends_with('.')
                        && !name.contains("..")
                        && !name.contains("@{")
                        && !name
                            .chars()
                            .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c))
                        && name.split('/').all(|part| !part.is_empty()
                            && !part.starts_with('.')
                            && !part.ends_with(".lock")),
                    "invalid Git branch or tag name"
                );
            }
        }
        Ok(())
    }
}

pub fn normalize_git_url(source: &str) -> anyhow::Result<String> {
    firemage_errors::ensure_valid!(
        source.len() <= 4096 && !source.chars().any(char::is_control),
        "invalid Git URL"
    );
    if source.contains("://") {
        return Ok(source.into());
    }
    // A bracketed IPv6 host contains colons before the SCP repository separator.
    let parts = if source
        .split_once('@')
        .is_some_and(|(_, host)| host.starts_with('['))
    {
        source
            .split_once("]:")
            .map(|(endpoint, path)| (&source[..endpoint.len() + 1], path))
    } else {
        source.split_once(':')
    };
    let (endpoint, path) = parts
        .ok_or_else(|| firemage_errors::invalid!("Git source requires an HTTPS or SSH URL"))?;
    firemage_errors::ensure_valid!(
        endpoint.contains('@') && !path.is_empty() && !path.starts_with('-'),
        "invalid Git SSH URL"
    );
    let mut url = url::Url::parse(&format!("ssh://{endpoint}/"))
        .map_err(|_| firemage_errors::invalid!("invalid Git SSH URL"))?;
    // SCP paths are literal; URL parsing must not interpret their escapes, queries or fragments.
    let path = path.replace('%', "%25");
    url.set_path(&if path.starts_with('/') {
        path
    } else {
        format!("/~/{path}")
    });
    Ok(url.to_string())
}

pub fn validate_git_url(source: &str, auth: &AssetSourceAuth) -> anyhow::Result<()> {
    let normalized = normalize_git_url(source)?;
    let url =
        url::Url::parse(&normalized).map_err(|_| firemage_errors::invalid!("invalid Git URL"))?;
    firemage_errors::ensure_valid!(
        url.host_str().is_some()
            && url.password().is_none()
            && url.fragment().is_none()
            && matches!(url.scheme(), "https" | "ssh")
            && url.port() != Some(0),
        "Git URL requires HTTPS or SSH without passwords or fragments"
    );
    if url.scheme() == "https" {
        firemage_errors::ensure_valid!(
            url.username().is_empty() && auth.ssh.is_none(),
            "HTTPS Git cannot use embedded credentials or SSH authentication"
        );
    } else {
        let ssh = auth
            .ssh
            .as_ref()
            .ok_or_else(|| firemage_errors::invalid!("SSH Git requires SSH authentication"))?;
        firemage_errors::ensure_valid!(
            url.query().is_none() && (url.username().is_empty() || url.username() == ssh.username),
            "SSH URL username conflicts with authentication"
        );
        firemage_errors::ensure_valid!(
            url.path() != "/" && !url.path().contains('\''),
            "invalid SSH repository path"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
