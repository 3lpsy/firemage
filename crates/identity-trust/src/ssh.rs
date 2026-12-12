use crate::ValidatedTrust;
use firemage_identity_ssh::TrustedHostKey;
use ssh_key::{Algorithm, PublicKey};

pub(super) fn validate(host: &str, port: u16, bytes: &[u8]) -> anyhow::Result<ValidatedTrust> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        firemage_errors::invalid!("SSH server trust must be UTF-8 public keys or known_hosts lines")
    })?;
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    let endpoint = if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    };
    let mut result = ValidatedTrust {
        canonical: vec![],
        fingerprints: vec![],
        ssh_keys: vec![],
    };
    for line in text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        firemage_errors::ensure_valid!(line.len() <= 65536, "SSH host key line exceeds 64 KiB");
        let parts: Vec<_> = line.split_whitespace().collect();
        let is_ca = parts.first() == Some(&"@cert-authority");
        firemage_errors::ensure_valid!(
            !parts[0].starts_with('@') || is_ca,
            "unsupported known_hosts marker; revoked keys cannot be trusted"
        );
        let offset = usize::from(is_ca);
        let raw = parts.get(offset).is_some_and(|value| {
            matches!(
                *value,
                "ssh-ed25519"
                    | "ssh-rsa"
                    | "ecdsa-sha2-nistp256"
                    | "ecdsa-sha2-nistp384"
                    | "ecdsa-sha2-nistp521"
            )
        });
        let key_offset = if raw {
            offset
        } else {
            let names = parts
                .get(offset)
                .ok_or_else(|| firemage_errors::invalid!("missing known_hosts endpoint"))?;
            firemage_errors::ensure_valid!(
                names.split(',').all(|name| is_endpoint(name, &endpoint)),
                "known_hosts entry must name exactly {endpoint}; wildcards and unrelated hosts are not allowed"
            );
            offset + 1
        };
        firemage_errors::ensure_valid!(
            parts.len() >= key_offset + 2,
            "SSH server trust requires a public key"
        );
        let key =
            PublicKey::from_openssh(&format!("{} {}", parts[key_offset], parts[key_offset + 1]))
                .map_err(|_| firemage_errors::invalid!("invalid SSH host public key"))?;
        match key.algorithm() {
            Algorithm::Ed25519 | Algorithm::Ecdsa { .. } => {}
            Algorithm::Rsa { .. } => {
                let rsa = key
                    .key_data()
                    .rsa()
                    .ok_or_else(|| firemage_errors::invalid!("invalid RSA host key"))?;
                let n = rsa
                    .n
                    .as_positive_bytes()
                    .ok_or_else(|| firemage_errors::invalid!("invalid RSA host modulus"))?;
                let bits =
                    n.len() * 8 - n.first().map_or(0, |value| value.leading_zeros() as usize);
                firemage_errors::ensure_valid!(
                    (2048..=4096).contains(&bits),
                    "SSH RSA host keys and certificate authorities must be 2048 to 4096 bits"
                );
            }
            _ => {
                return Err(firemage_errors::invalid!(
                    "unsupported SSH host key algorithm"
                ));
            }
        }
        let encoded = key.to_bytes()?;
        if result
            .ssh_keys
            .iter()
            .any(|existing| existing.key == encoded && existing.is_ca == is_ca)
        {
            continue;
        }
        firemage_errors::ensure_valid!(
            result.ssh_keys.len() < 32,
            "server trust permits at most 32 host keys or CAs"
        );
        let canonical = format!(
            "{}{} {}\n",
            if is_ca { "@cert-authority " } else { "" },
            endpoint,
            key.to_openssh()?
        );
        result.canonical.extend(canonical.as_bytes());
        result
            .fingerprints
            .push(key.fingerprint(ssh_key::HashAlg::Sha256).to_string());
        result.ssh_keys.push(TrustedHostKey {
            key: encoded,
            is_ca,
        });
    }
    firemage_errors::ensure_valid!(
        !result.ssh_keys.is_empty(),
        "preapproved SSH trust requires at least one host key or CA"
    );
    Ok(result)
}

fn is_endpoint(name: &str, endpoint: &str) -> bool {
    use base64::{Engine, engine::general_purpose::STANDARD};
    if name.eq_ignore_ascii_case(endpoint) {
        return true;
    }
    let Some(hashed) = name.strip_prefix("|1|") else {
        return false;
    };
    let Some((salt, expected)) = hashed.split_once('|') else {
        return false;
    };
    let Ok(salt) = STANDARD.decode(salt) else {
        return false;
    };
    let Ok(expected) = STANDARD.decode(expected) else {
        return false;
    };
    if salt.len() != 20 || expected.len() != 20 {
        return false;
    }
    let digest = || -> Result<Vec<u8>, openssl::error::ErrorStack> {
        let key = openssl::pkey::PKey::hmac(&salt)?;
        // SHA-1 is used only for OpenSSH's hashed hostname format, never for signatures.
        let mut signer = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha1(), &key)?;
        signer.sign_oneshot_to_vec(endpoint.as_bytes())
    };
    digest().is_ok_and(|actual| openssl::memcmp::eq(&actual, &expected))
}
