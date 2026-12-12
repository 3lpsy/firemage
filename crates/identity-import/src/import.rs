use crate::{
    ImportRequest, ImportResponse, certificate, conversion, openssh, pem,
    private::{csr, parse_private},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_managed_identity_types::{
    IdentityPurpose, MAX_IMPORT_BYTES, MAX_PRIVATE_BYTES, UnlockMode,
};

use sha2::{Digest, Sha256};
use ssh_key::{HashAlg, LineEnding, PrivateKey};
use zeroize::Zeroizing;

pub type ImportedIdentity = ImportResponse;
pub fn import_material(input: &ImportRequest) -> anyhow::Result<ImportedIdentity> {
    anyhow::ensure!(
        input.passphrase.expose().len() <= 1024 && !input.passphrase.expose().contains('\0'),
        "invalid passphrase length"
    );
    anyhow::ensure!(
        input.private_key_base64.is_some() != input.generate.is_some(),
        "provide either one key upload or a generation request"
    );
    anyhow::ensure!(
        !input.replace_certificate || input.purpose != IdentityPurpose::GitSigning,
        "Git signing credentials do not use certificates"
    );
    anyhow::ensure!(
        !input.replace_certificate || input.certificate_base64.is_some(),
        "certificate replacement requires an explicit certificate"
    );
    let certificate = input
        .certificate_base64
        .as_deref()
        .map(pem::upload)
        .transpose()?;
    let private = input
        .private_key_base64
        .as_ref()
        .map(|value| pem::upload(value.expose()))
        .transpose()?;
    if let Some(bytes) = &private {
        anyhow::ensure!(
            bytes.len() <= MAX_IMPORT_BYTES,
            "private key input exceeds 1 MiB"
        );
        if bytes
            .trim_ascii()
            .starts_with(b"-----BEGIN OPENSSH PRIVATE KEY-----")
        {
            anyhow::ensure!(
                input.purpose != IdentityPurpose::HttpsClient,
                "OpenSSH keys are supported for SSH authentication and Git signing; convert to PKCS#8 for HTTPS"
            );
            let (key, encrypted) = openssh::parse_private(bytes, input.passphrase.expose())?;
            ensure_manual(input, encrypted)?;
            return ssh_result(
                &key,
                certificate.as_deref().map(Vec::as_slice),
                encrypted,
                input.purpose,
            );
        }
    }
    let (key, encrypted, pfx_chain) = if let Some(algorithm) = input.generate {
        anyhow::ensure!(
            input.unlock_mode == UnlockMode::Managed,
            "generated keys use automatic vault unlocking"
        );
        (conversion::generate(algorithm)?, false, None)
    } else {
        parse_private(
            private
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("a private key is required"))?,
            input.passphrase.expose(),
        )?
    };
    ensure_manual(input, encrypted)?;
    if input.purpose != IdentityPurpose::HttpsClient {
        anyhow::ensure!(
            pfx_chain.is_none(),
            "PFX is an HTTPS certificate container; use a private key and OpenSSH user certificate for SSH authentication"
        );
        return ssh_result(
            &conversion::openssh(&key)?,
            certificate.as_deref().map(Vec::as_slice),
            encrypted,
            input.purpose,
        );
    }
    let algorithm = conversion::algorithm(&key, true)?;
    let (info, public_certificate) = if input.replace_certificate {
        let (info, cert) = certificate::tls(
            certificate.as_deref().ok_or_else(|| {
                anyhow::anyhow!("certificate replacement requires an explicit certificate")
            })?,
            &key,
        )?;
        (Some(info), Some(cert))
    } else if let Some(chain) = pfx_chain {
        anyhow::ensure!(
            certificate.is_none(),
            "PFX already contains its certificate; do not supply a second certificate"
        );
        let (info, cert) = certificate::tls_chain(&chain, &key)?;
        (Some(info), Some(cert))
    } else if let Some(bytes) = certificate {
        let (info, cert) = certificate::tls(&bytes, &key)?;
        (Some(info), Some(cert))
    } else {
        anyhow::ensure!(
            input.generate.is_some(),
            "HTTPS credentials require a matching client certificate"
        );
        (None, None)
    };
    let canonical = Zeroizing::new(
        key.private_key_to_pem_pkcs8()
            .map_err(|_| anyhow::anyhow!("private key normalization failed"))?,
    );
    anyhow::ensure!(
        canonical.len() <= MAX_PRIVATE_BYTES,
        "normalized private key exceeds 64 KiB"
    );
    let public = key
        .public_key_to_der()
        .map_err(|_| anyhow::anyhow!("cannot encode public key"))?;
    let fingerprint = format!(
        "SHA256:{}",
        STANDARD
            .encode(Sha256::digest(&public))
            .trim_end_matches('=')
    );
    let public_key = String::from_utf8(
        key.public_key_to_pem()
            .map_err(|_| anyhow::anyhow!("cannot encode public key"))?,
    )
    .map_err(|_| anyhow::anyhow!("cannot encode public key"))?;
    Ok(ImportResponse {
        canonical_key_base64: STANDARD.encode(canonical.as_slice()).into(),
        public_key,
        public_certificate,
        public_csr: if info.is_none() {
            Some(csr(&key, input.csr_subject.as_deref())?)
        } else {
            None
        },
        algorithm,
        fingerprint,
        public_key_digest: crate::digest::spki(&public),
        encrypted,
        certificate: info,
    })
}
fn ensure_manual(input: &ImportRequest, encrypted: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        input.unlock_mode != UnlockMode::Manual
            || (encrypted && !input.passphrase.expose().is_empty()),
        "manual unlocking requires a key encrypted with a nonempty passphrase"
    );
    Ok(())
}
fn ssh_result(
    key: &PrivateKey,
    certificate: Option<&[u8]>,
    encrypted: bool,
    purpose: IdentityPurpose,
) -> anyhow::Result<ImportResponse> {
    let algorithm = key.algorithm().to_string();
    anyhow::ensure!(
        algorithm == "ssh-ed25519"
            || algorithm == "ssh-rsa"
            || algorithm.starts_with("ecdsa-sha2-nistp"),
        "unsupported SSH private key algorithm"
    );
    if let Some(rsa) = key.key_data().rsa() {
        let n = rsa
            .public
            .n
            .as_positive_bytes()
            .ok_or_else(|| anyhow::anyhow!("invalid RSA modulus"))?;
        let bits = n.len() * 8 - n.first().map_or(8, |byte| byte.leading_zeros() as usize);
        anyhow::ensure!(
            (2048..=4096).contains(&bits),
            "SSH RSA keys must contain 2048 to 4096 bits"
        );
    }
    if let Some(rsa) = key.key_data().rsa() {
        conversion::ensure_ssh_rsa(rsa)?;
    } else {
        let proof = key
            .sign("firemage-import", HashAlg::Sha256, b"key-consistency")
            .map_err(|_| anyhow::anyhow!("private key components are inconsistent"))?;
        key.public_key()
            .verify("firemage-import", b"key-consistency", &proof)
            .map_err(|_| anyhow::anyhow!("private key does not match its public key"))?;
    }
    let (certificate, public_certificate) = match certificate {
        Some(bytes) => {
            anyhow::ensure!(
                purpose == IdentityPurpose::SshAuth,
                "Git signing credentials cannot contain an SSH authentication certificate"
            );
            let (info, cert) = certificate::ssh(bytes, key.public_key())?;
            (Some(info), Some(cert))
        }
        None => (None, None),
    };
    let canonical = key
        .to_openssh(LineEnding::LF)
        .map_err(|_| anyhow::anyhow!("private key normalization failed"))?;
    anyhow::ensure!(
        canonical.len() <= MAX_PRIVATE_BYTES,
        "normalized key exceeds 64 KiB"
    );
    Ok(ImportResponse {
        canonical_key_base64: STANDARD.encode(canonical.as_bytes()).into(),
        public_key: key
            .public_key()
            .to_openssh()
            .map_err(|_| anyhow::anyhow!("public key encoding failed"))?,
        public_certificate,
        public_csr: None,
        algorithm,
        fingerprint: key.public_key().fingerprint(HashAlg::Sha256).to_string(),
        public_key_digest: crate::digest::ssh(key.public_key())?,
        encrypted,
        certificate,
    })
}
