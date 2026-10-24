use crate::{Policy, Reader};
use signature::Verifier;
use ssh_encoding::Decode;
use ssh_key::{Algorithm, Signature};

#[derive(Clone, Debug)]
pub struct SignDetails {
    pub remote_user: Option<String>,
    pub destination_verified: bool,
}
pub enum RequestDecision {
    List,
    Bind,
    Sign(SignDetails),
}
pub struct AgentConnection {
    policy: Policy,
    binding: Option<(Vec<u8>, Vec<u8>)>,
    observed_host: Option<String>,
}
impl AgentConnection {
    pub fn new(policy: Policy) -> anyhow::Result<Self> {
        policy.validate()?;
        Ok(Self {
            policy,
            binding: None,
            observed_host: None,
        })
    }
    pub fn host_fingerprint(&self) -> Option<String> {
        let Some((_, host)) = self.binding.as_ref() else {
            return self.observed_host.clone();
        };
        if let Ok(key) = ssh_key::PublicKey::from_bytes(host) {
            return Some(key.fingerprint(ssh_key::HashAlg::Sha256).to_string());
        }
        ssh_key::Certificate::from_bytes(host).ok().map(|cert| {
            ssh_key::PublicKey::from(cert.public_key().clone())
                .fingerprint(ssh_key::HashAlg::Sha256)
                .to_string()
        })
    }
    pub fn authorize(&mut self, message: &[u8], now: i64) -> anyhow::Result<RequestDecision> {
        let policy = &self.policy;
        policy.ensure_current(now)?;
        let mut reader = Reader::new(message)?;
        match reader.byte()? {
            11 => {
                reader.ensure_end()?;
                Ok(RequestDecision::List)
            }
            13 => {
                anyhow::ensure!(
                    reader.string()? == policy.key,
                    "identity is not granted to this binding"
                );
                let data = reader.string()?;
                let flags = reader.number()?;
                reader.ensure_end()?;
                if let Some((_, host)) = &self.binding {
                    policy.ensure_host(host, now)?;
                }
                let binding = self
                    .binding
                    .as_ref()
                    .map(|(session, host)| (session.as_slice(), host.as_slice()));
                Ok(RequestDecision::Sign(crate::auth::validate(
                    policy, data, flags, binding,
                )?))
            }
            27 => {
                anyhow::ensure!(
                    policy.purpose == firemage_managed_identity_types::IdentityPurpose::SshAuth,
                    "Git signing does not accept session bindings"
                );
                anyhow::ensure!(
                    reader.text()? == "session-bind@openssh.com",
                    "SSH agent extension is not permitted"
                );
                anyhow::ensure!(
                    self.binding.is_none(),
                    "SSH agent connection is already session-bound"
                );
                let host = reader.string()?;
                self.observed_host = ssh_key::PublicKey::from_bytes(host)
                    .ok()
                    .or_else(|| {
                        ssh_key::Certificate::from_bytes(host)
                            .ok()
                            .map(|cert| ssh_key::PublicKey::from(cert.public_key().clone()))
                    })
                    .map(|key| key.fingerprint(ssh_key::HashAlg::Sha256).to_string());
                let session = reader.string()?;
                anyhow::ensure!(
                    (16..=128).contains(&session.len()),
                    "invalid SSH session identifier"
                );
                let mut encoded_signature = reader.string()?;
                let signature = Signature::decode(&mut encoded_signature)
                    .map_err(|_| anyhow::anyhow!("invalid SSH host signature"))?;
                anyhow::ensure!(
                    encoded_signature.is_empty(),
                    "trailing SSH host signature data"
                );
                ensure_signature_algorithm(&signature)?;
                anyhow::ensure!(reader.byte()? == 0, "SSH agent forwarding is not supported");
                reader.ensure_end()?;
                let key = policy.ensure_host(host, now)?;
                key.key_data()
                    .verify(session, &signature)
                    .map_err(|_| anyhow::anyhow!("SSH session binding signature is invalid"))?;
                self.binding = Some((session.to_vec(), host.to_vec()));
                Ok(RequestDecision::Bind)
            }
            _ => anyhow::bail!("SSH agent operation is not permitted"),
        }
    }
}
pub(crate) fn ensure_signature_algorithm(signature: &Signature) -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(
            signature.algorithm(),
            Algorithm::Ed25519 | Algorithm::Ecdsa { .. } | Algorithm::Rsa { hash: Some(_) }
        ),
        "unsupported SSH signature algorithm; RSA SHA-1 and DSA are disabled"
    );
    Ok(())
}
