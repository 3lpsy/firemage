//! Bounded OpenSSH private-key import with short positive ECDSA scalar compatibility.
mod container;
mod scalar;

use ssh_key::{Kdf, PrivateKey};
use zeroize::Zeroizing;

/// Parses binary openssh-key-v1 material. Cryptography and final key decoding remain upstream.
pub fn parse(bytes: &[u8], password: &[u8]) -> anyhow::Result<(PrivateKey, bool)> {
    anyhow::ensure!(
        bytes.len() <= 1024 * 1024,
        "OpenSSH private key exceeds 1 MiB"
    );
    let envelope = container::Envelope::parse(bytes).map_err(invalid)?;
    match &envelope.kdf {
        Kdf::None => {}
        Kdf::Bcrypt { salt, rounds } => anyhow::ensure!(
            (1..=64).contains(rounds) && (16..=64).contains(&salt.len()),
            "OpenSSH key protection exceeds the bcrypt limit of 64 rounds; re-export with a lower work factor"
        ),
        _ => anyhow::bail!("unsupported OpenSSH key protection"),
    }
    let encrypted = envelope.cipher.is_some();
    let decoded = if encrypted {
        // Upstream validates the original encrypted envelope before password work begins.
        let key = PrivateKey::from_bytes(bytes).map_err(invalid)?;
        let (cipher_key, iv) = key
            .kdf()
            .derive_key_and_iv(key.cipher(), password)
            .map_err(|_| protected())?;
        let iv = Zeroizing::new(iv);
        let mut plain = Zeroizing::new(envelope.private.to_vec());
        key.cipher()
            .decrypt(&cipher_key, &iv, &mut plain, envelope.tag)
            .map_err(|_| protected())?;
        envelope.decode(&plain).map_err(|_| protected())?
    } else {
        anyhow::ensure!(
            envelope.kdf.is_none(),
            "invalid OpenSSH private key protection"
        );
        envelope.decode(envelope.private).map_err(invalid)?
    };
    Ok((decoded, encrypted))
}

fn invalid(error: ssh_key::Error) -> anyhow::Error {
    match error {
        ssh_key::Error::AlgorithmUnknown | ssh_key::Error::AlgorithmUnsupported { .. } => {
            anyhow::anyhow!("OpenSSH private key uses an unsupported key or encryption algorithm")
        }
        _ => anyhow::anyhow!(
            "OpenSSH private key data is incomplete or invalid; import the complete private key, including its BEGIN and END lines"
        ),
    }
}

fn protected() -> anyhow::Error {
    anyhow::anyhow!("incorrect passphrase or invalid encrypted OpenSSH key")
}

#[cfg(test)]
mod tests;
