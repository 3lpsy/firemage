use firemage_identity_ssh::TrustedHostKey;
use firemage_managed_identity_types::{SshTrustMode, TrustConfiguration};

pub struct ValidatedTrust {
    pub canonical: Vec<u8>,
    pub fingerprints: Vec<String>,
    pub ssh_keys: Vec<TrustedHostKey>,
}
pub fn validate_trust(
    configuration: &TrustConfiguration,
    bytes: &[u8],
) -> anyhow::Result<ValidatedTrust> {
    firemage_errors::ensure_valid!(
        bytes.len() <= 1024 * 1024,
        "server trust material exceeds 1 MiB"
    );
    match configuration {
        TrustConfiguration::Ssh {
            host, port, mode, ..
        } => {
            firemage_managed_identity_types::ensure_identity_endpoint(host, *port)?;
            if bytes.is_empty() && *mode == SshTrustMode::Tofu {
                return Ok(ValidatedTrust {
                    canonical: vec![],
                    fingerprints: vec![],
                    ssh_keys: vec![],
                });
            }
            crate::ssh::validate(host, *port, bytes)
        }
        TrustConfiguration::Tls { roots_mode } => crate::tls::validate(*roots_mode, bytes),
    }
}
