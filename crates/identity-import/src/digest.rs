use base64::{Engine, engine::general_purpose::STANDARD};
use openssl::{
    bn::{BigNum, BigNumContext},
    ec::{EcGroup, EcKey, EcPoint},
    nid::Nid,
    pkey::{Id, PKey, Public},
    rsa::Rsa,
};
use sha2::{Digest, Sha256};

pub(crate) fn spki(bytes: &[u8]) -> String {
    format!(
        "SHA256:{}",
        STANDARD.encode(Sha256::digest(bytes)).trim_end_matches('=')
    )
}
pub(crate) fn ssh(key: &ssh_key::PublicKey) -> anyhow::Result<String> {
    let data = key.key_data();
    let key: PKey<Public> = if let Some(key) = data.ed25519() {
        PKey::public_key_from_raw_bytes(key.as_ref(), Id::ED25519)?
    } else if let Some(key) = data.rsa() {
        PKey::from_rsa(Rsa::from_public_components(
            BigNum::from_slice(
                key.n
                    .as_positive_bytes()
                    .ok_or_else(|| anyhow::anyhow!("invalid RSA modulus"))?,
            )?,
            BigNum::from_slice(
                key.e
                    .as_positive_bytes()
                    .ok_or_else(|| anyhow::anyhow!("invalid RSA exponent"))?,
            )?,
        )?)?
    } else if let Some(key) = data.ecdsa() {
        let nid = match key.curve() {
            ssh_key::EcdsaCurve::NistP256 => Nid::X9_62_PRIME256V1,
            ssh_key::EcdsaCurve::NistP384 => Nid::SECP384R1,
            ssh_key::EcdsaCurve::NistP521 => Nid::SECP521R1,
        };
        let group = EcGroup::from_curve_name(nid)?;
        let mut context = BigNumContext::new()?;
        let point = EcPoint::from_bytes(&group, key.as_sec1_bytes(), &mut context)?;
        PKey::from_ec_key(EcKey::from_public_key(&group, &point)?)?
    } else {
        anyhow::bail!("unsupported public key");
    };
    Ok(spki(&key.public_key_to_der()?))
}
