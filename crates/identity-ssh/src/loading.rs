use crate::{Policy, Reader, write_string};
use firemage_managed_identity_types::IdentityPurpose;
use firemage_redact::Secret;
use serde::{Deserialize, Serialize};
use ssh_encoding::Encode;
use ssh_key::{Certificate, PrivateKey};
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug, Serialize, Deserialize)]
pub struct KeyLoad {
    pub private_key: Secret<String>,
    pub policies: Vec<Policy>,
}
impl Drop for KeyLoad {
    fn drop(&mut self) {
        let mut key = std::mem::take(&mut self.private_key).into_inner();
        key.zeroize();
    }
}
impl KeyLoad {
    pub fn encode(&self) -> anyhow::Result<Zeroizing<Vec<u8>>> {
        anyhow::ensure!(
            !self.policies.is_empty() && self.policies.len() <= 32,
            "invalid SSH worker binding count"
        );
        anyhow::ensure!(
            self.private_key.expose().len() <= 65536,
            "SSH key exceeds its size limit"
        );
        let key = PrivateKey::from_openssh(self.private_key.expose())
            .map_err(|_| anyhow::anyhow!("invalid canonical SSH key"))?;
        anyhow::ensure!(!key.is_encrypted(), "SSH worker requires an unlocked key");
        let first = &self.policies[0];
        for policy in &self.policies {
            policy.validate()?;
            anyhow::ensure!(
                policy.key == first.key
                    && policy.purpose == first.purpose
                    && policy.require_host_bound == first.require_host_bound,
                "SSH backend cannot mix key purposes or host-bound modes"
            );
        }
        if first.purpose == IdentityPurpose::SshAuth && first.require_host_bound {
            let mut size = 0usize;
            for policy in &self.policies {
                let keys: usize = policy.hosts.iter().map(|host| host.key.len() + 5).sum();
                for user in &policy.users {
                    size = size.saturating_add(40 + user.len() + policy.host.len() + keys);
                }
            }
            anyhow::ensure!(
                size <= 128 * 1024,
                "SSH grant restrictions exceed 128 KiB; reduce granted destinations, usernames, or host keys"
            );
        }
        let certificate = if first.certificate.is_some() {
            Some(
                Certificate::from_bytes(&first.key)
                    .map_err(|_| anyhow::anyhow!("invalid SSH user certificate"))?,
            )
        } else {
            None
        };
        anyhow::ensure!(
            match &certificate {
                Some(cert) => cert.public_key() == key.public_key().key_data(),
                None => key.public_key().to_bytes()? == first.key,
            },
            "SSH backend key does not match its grant"
        );
        let constrained = first.purpose == IdentityPurpose::SshAuth && first.require_host_bound;
        let mut packet = Zeroizing::new(vec![if constrained { 25 } else { 17 }]);
        let mut encoded = Zeroizing::new(Vec::new());
        key.key_data()
            .encode(&mut *encoded)
            .map_err(|_| anyhow::anyhow!("SSH key encoding failed"))?;
        if let Some(cert) = certificate {
            let mut public = Reader::new(&first.key)?;
            write_string(&mut packet, public.string()?);
            write_string(&mut packet, &cert.to_bytes()?);
            let mut private = Reader::new(&encoded)?;
            let algorithm = private.text()?;
            let skip = if algorithm == "ssh-rsa" || algorithm.starts_with("ecdsa-") {
                2
            } else {
                0
            };
            for _ in 0..skip {
                private.string()?;
            }
            let count = if algorithm == "ssh-rsa" {
                4
            } else if algorithm.starts_with("ecdsa-") {
                1
            } else if algorithm == "ssh-ed25519" {
                2
            } else {
                anyhow::bail!("unsupported SSH certificate key algorithm")
            };
            for _ in 0..count {
                write_string(&mut packet, private.string()?);
            }
            private.ensure_end()?;
        } else {
            packet.extend_from_slice(&encoded);
        }
        write_string(&mut packet, b"firemage-managed");
        if constrained {
            packet.push(255);
            write_string(&mut packet, b"restrict-destination-v00@openssh.com");
            write_string(&mut packet, &constraints(&self.policies));
        }
        anyhow::ensure!(
            packet.len() <= crate::framing::MAX_AGENT_MESSAGE,
            "SSH key and grant restrictions exceed the 256 KiB agent message limit"
        );
        Ok(packet)
    }
}
fn constraints(policies: &[Policy]) -> Vec<u8> {
    let mut constraints = Vec::new();
    for policy in policies {
        for user in &policy.users {
            let mut from = Vec::new();
            for _ in 0..3 {
                write_string(&mut from, b"");
            }
            let mut to = Vec::new();
            write_string(&mut to, user.as_bytes());
            write_string(&mut to, policy.host.as_bytes());
            write_string(&mut to, b"");
            for host in &policy.hosts {
                write_string(&mut to, &host.key);
                to.push(u8::from(host.is_ca));
            }
            let mut item = Vec::new();
            write_string(&mut item, &from);
            write_string(&mut item, &to);
            write_string(&mut item, b"");
            write_string(&mut constraints, &item);
        }
    }
    constraints
}
