use crate::wire::Reader;
use anyhow::{Result, ensure};
use signature::Verifier;
use ssh_encoding::Decode;
use ssh_key::{Certificate, PublicKey, Signature};

pub(crate) fn verify(
    algorithm: &str,
    blob: &[u8],
    signature: &[u8],
    hash: &[u8],
) -> Result<PublicKey> {
    let certificate = algorithm.ends_with("-cert-v01@openssh.com");
    let signature_algorithm = algorithm
        .strip_suffix("-cert-v01@openssh.com")
        .unwrap_or(algorithm);
    let public = if certificate {
        let certificate = Certificate::from_bytes(blob)?;
        PublicKey::new(certificate.public_key().clone(), "")
    } else {
        PublicKey::from_bytes(blob)?
    };
    let expected_key = if signature_algorithm.starts_with("rsa-sha2-") {
        "ssh-rsa"
    } else {
        signature_algorithm
    };
    ensure!(
        public.algorithm().as_str() == expected_key,
        "SSH host key differs from negotiated algorithm"
    );
    let mut fields = Reader(signature);
    let name = std::str::from_utf8(fields.string()?)?;
    let bytes = fields.string()?;
    fields.end()?;
    ensure!(
        name == signature_algorithm,
        "SSH signature differs from negotiated algorithm"
    );
    if name == "ssh-rsa" {
        let rsa = public
            .key_data()
            .rsa()
            .ok_or_else(|| anyhow::anyhow!("SSH RSA host key required"))?;
        let key = rsa::pkcs1v15::VerifyingKey::<sha1::Sha1>::try_from(rsa)?;
        key.verify(hash, &rsa::pkcs1v15::Signature::try_from(bytes)?)?;
    } else {
        let mut reader = signature;
        let signature = Signature::decode(&mut reader)?;
        ensure!(reader.is_empty(), "trailing SSH signature data");
        Verifier::verify(&public, hash, &signature)?;
    }
    Ok(public)
}
