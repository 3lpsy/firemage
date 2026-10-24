use firemage_identity_worker::Reason;
use firemage_managed_identity_types::{CertificateInfo, IdentityPurpose};
use serde::{Deserialize, Serialize};
use ssh_key::{Certificate, PublicKey, certificate::CertType};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrustedHostKey {
    pub key: Vec<u8>,
    pub is_ca: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Policy {
    pub binding_id: String,
    pub identity_id: String,
    pub purpose: IdentityPurpose,
    pub key: Vec<u8>,
    pub certificate: Option<CertificateInfo>,
    pub require_host_bound: bool,
    pub host: String,
    pub users: Vec<String>,
    pub hosts: Vec<TrustedHostKey>,
}
impl Policy {
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_managed_identity_types::ensure_identity_id(&self.binding_id)?;
        firemage_managed_identity_types::ensure_identity_id(&self.identity_id)?;
        anyhow::ensure!(
            self.key.len() <= 65536 && !self.key.is_empty(),
            "invalid SSH public identity size"
        );
        anyhow::ensure!(
            self.hosts.len() <= 32 && self.users.len() <= 32,
            "SSH binding exceeds its policy limits"
        );
        anyhow::ensure!(
            self.purpose != IdentityPurpose::HttpsClient,
            "HTTPS credentials cannot use the SSH agent"
        );
        if self.purpose == IdentityPurpose::GitSigning {
            anyhow::ensure!(
                self.certificate.is_none() && self.hosts.is_empty() && self.users.is_empty(),
                "Git signing cannot grant SSH authentication"
            );
            PublicKey::from_bytes(&self.key)
                .map_err(|_| anyhow::anyhow!("invalid Git signing public key"))?;
        } else {
            let endpoint = if self.host.parse::<std::net::Ipv6Addr>().is_ok() {
                format!("[{}]", self.host)
            } else {
                self.host.clone()
            };
            firemage_managed_identity_types::ensure_identity_endpoint(&endpoint, 22)?;
            anyhow::ensure!(
                !self.users.is_empty(),
                "SSH authentication requires permitted usernames"
            );
            for user in &self.users {
                anyhow::ensure!(
                    !user.is_empty()
                        && user.len() <= 128
                        && user
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._-@".contains(&byte)),
                    "invalid SSH remote username"
                );
            }
            anyhow::ensure!(
                !self.hosts.is_empty(),
                "SSH server trust has no approved keys"
            );
            for host in &self.hosts {
                PublicKey::from_bytes(&host.key)
                    .map_err(|_| anyhow::anyhow!("invalid SSH server trust key"))?;
            }
            if let Some(metadata) = &self.certificate {
                let cert = Certificate::from_bytes(&self.key)
                    .map_err(|_| anyhow::anyhow!("invalid SSH user certificate"))?;
                anyhow::ensure!(
                    cert.cert_type() == CertType::User,
                    "SSH authentication requires a user certificate"
                );
                cert.verify_signature()
                    .map_err(|_| anyhow::anyhow!("SSH certificate signature is invalid"))?;
                super::session::ensure_signature_algorithm(cert.signature())?;
                anyhow::ensure!(
                    metadata.kind == "ssh_user"
                        && metadata.valid_after
                            == i64::try_from(cert.valid_after()).unwrap_or(i64::MAX)
                        && metadata.valid_before
                            == i64::try_from(cert.valid_before()).unwrap_or(i64::MAX)
                        && metadata.principals == cert.valid_principals(),
                    "SSH certificate metadata does not match its signed constraints"
                );
                anyhow::ensure!(
                    cert.critical_options().is_empty(),
                    "SSH certificate has unsupported critical options"
                );
            } else {
                PublicKey::from_bytes(&self.key)
                    .map_err(|_| anyhow::anyhow!("invalid SSH authentication public key"))?;
            }
        }
        Ok(())
    }
    pub fn ensure_current(&self, now: i64) -> anyhow::Result<()> {
        if let Some(cert) = &self.certificate {
            anyhow::ensure!(
                now >= cert.valid_after && now < cert.valid_before,
                Reason::CertificateExpired
            );
        }
        Ok(())
    }
    pub fn ensure_host(&self, bytes: &[u8], now: i64) -> anyhow::Result<PublicKey> {
        if let Ok(key) = PublicKey::from_bytes(bytes) {
            anyhow::ensure!(
                self.hosts
                    .iter()
                    .any(|allowed| !allowed.is_ca && allowed.key == bytes),
                Reason::HostNotApproved
            );
            return Ok(key);
        }
        let cert = Certificate::from_bytes(bytes)
            .map_err(|_| anyhow::anyhow!("invalid SSH host key or certificate"))?;
        anyhow::ensure!(
            cert.cert_type() == CertType::Host && cert.critical_options().is_empty(),
            Reason::HostCertificateInvalid
        );
        anyhow::ensure!(
            now >= 0 && now as u64 >= cert.valid_after() && (now as u64) < cert.valid_before(),
            Reason::HostCertificateInvalid
        );
        anyhow::ensure!(
            cert.valid_principals()
                .iter()
                .any(|principal| principal == &self.host),
            Reason::HostCertificateInvalid
        );
        cert.verify_signature()
            .map_err(|_| anyhow::anyhow!("SSH host certificate signature is invalid"))?;
        let ca = PublicKey::new(cert.signature_key().clone(), "").to_bytes()?;
        anyhow::ensure!(
            self.hosts
                .iter()
                .any(|allowed| allowed.is_ca && allowed.key == ca),
            Reason::HostNotApproved
        );
        super::session::ensure_signature_algorithm(cert.signature())?;
        Ok(PublicKey::new(cert.public_key().clone(), ""))
    }
}
