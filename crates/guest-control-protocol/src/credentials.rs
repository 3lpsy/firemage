use serde::{Deserialize, Serialize};
use std::{io, net::IpAddr};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialProjection {
    pub binding: uuid::Uuid,
    pub alias: String,
    pub user: String,
    pub public_key: String,
    pub certificate: Option<String>,
    pub known_hosts: String,
    pub host: Option<String>,
    pub port: u16,
    #[serde(default)]
    pub ssh_transport: Option<std::net::SocketAddr>,
    pub remote_user: Option<String>,
    pub require_host_bound: bool,
    pub configure_git: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialProjections {
    pub gateway: IpAddr,
    pub broker_port: u16,
    pub bindings: Vec<CredentialProjection>,
}
impl CredentialProjections {
    pub fn ensure_valid(&self) -> io::Result<()> {
        let invalid = || io::Error::other("invalid credential projection");
        if self.gateway.is_unspecified()
            || self.gateway.is_multicast()
            || self.broker_port < 1024
            || self.bindings.len() > 32
        {
            return Err(invalid());
        }
        let mut aliases = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        let mut git = false;
        for binding in &self.bindings {
            if binding.alias == "config" {
                return Err(io::Error::other(
                    "credential binding alias 'config' is reserved for the shared SSH configuration; choose another alias",
                ));
            }
            if binding.binding.is_nil()
                || !ids.insert(binding.binding)
                || !aliases.insert(&binding.alias)
                || !token(&binding.alias, 64)
                || !token(&binding.user, 64)
                || binding.port == 0
                || binding.host.is_some() != binding.ssh_transport.is_some()
                || binding.ssh_transport.is_some_and(|address| {
                    address.ip().is_unspecified()
                        || address.ip().is_multicast()
                        || address.port() < 1024
                })
                || binding.public_key.len() > 32768
                || binding
                    .certificate
                    .as_ref()
                    .is_some_and(|cert| cert.len() > 32768)
                || binding.known_hosts.len() > 65536
            {
                return Err(invalid());
            }
            if binding.host.as_ref().is_some_and(|host| {
                host.is_empty()
                    || host.len() > 253
                    || !host
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
            }) || binding.remote_user.as_ref().is_some_and(|user| {
                user.is_empty()
                    || user.len() > 128
                    || !user
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-@".contains(&byte))
            }) {
                return Err(invalid());
            }
            if binding.configure_git {
                if git || binding.host.is_some() {
                    return Err(invalid());
                }
                git = true;
            }
            for text in [
                binding.public_key.as_str(),
                binding.certificate.as_deref().unwrap_or_default(),
                binding.known_hosts.as_str(),
            ] {
                if text
                    .bytes()
                    .any(|byte| byte == 0 || (byte.is_ascii_control() && byte != b'\n'))
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}
fn token(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

impl CredentialProjection {
    pub fn ssh_configuration(&self, path: &str) -> io::Result<String> {
        let binding = self;
        if !path.starts_with('/')
            || path
                .bytes()
                .any(|b| !b.is_ascii_alphanumeric() && !b"/._-".contains(&b))
        {
            return Err(io::Error::other("invalid credential projection path"));
        }
        let Some(host) = &binding.host else {
            return Ok(String::new());
        };
        let transport = binding
            .ssh_transport
            .ok_or_else(|| io::Error::other("missing SSH tunnel transport"))?;
        let identity_file = if binding.certificate.is_some() {
            "key-cert.pub"
        } else {
            "key.pub"
        };
        let mut output = format!(
            "Host {}\n  HostName {}\n  Port {}\n  HostKeyAlias {host}\n  IdentityAgent {path}/agent.sock\n  IdentityFile {path}/{identity_file}\n  UserKnownHostsFile {path}/known_hosts\n  GlobalKnownHostsFile /dev/null\n  StrictHostKeyChecking yes\n  IdentitiesOnly yes\n  ForwardAgent no\n  PubkeyAuthentication {}\n",
            binding.alias,
            transport.ip(),
            transport.port(),
            if binding.require_host_bound {
                "host-bound"
            } else {
                "unbound"
            }
        );
        if let Some(user) = &binding.remote_user {
            output.push_str(&format!("  User {user}\n"));
        }
        if binding.certificate.is_some() {
            output.push_str(&format!("  CertificateFile {path}/key-cert.pub\n"));
        }
        Ok(output)
    }
}
