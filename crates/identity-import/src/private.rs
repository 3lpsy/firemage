use crate::{kdf, pem};
use openssl::{
    hash::MessageDigest,
    pkcs12::Pkcs12,
    pkey::{PKey, Private},
    x509::{X509NameBuilder, X509Req},
};
pub(crate) fn parse_private(
    bytes: &[u8],
    password: &str,
) -> anyhow::Result<(PKey<Private>, bool, Option<Vec<openssl::x509::X509>>)> {
    if let Some(pem::PemBlock {
        label,
        bytes: der,
        is_legacy_encrypted: legacy_encrypted,
    }) = pem::decode(bytes)?
    {
        let encrypted = label == "ENCRYPTED PRIVATE KEY" || legacy_encrypted;
        if label == "ENCRYPTED PRIVATE KEY" {
            kdf::encrypted_pkcs8(&der, &mut kdf::Budget::default())?;
        } else {
            anyhow::ensure!(
                ["PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY"].contains(&label.as_str()),
                "unsupported PEM private key type"
            );
        }
        let key =
            PKey::private_key_from_pem_passphrase(bytes, password.as_bytes()).map_err(|_| {
                anyhow::anyhow!(
                    "incorrect passphrase, unsupported encryption or invalid PEM private key"
                )
            })?;
        return Ok((key, encrypted, None));
    }
    let fields = crate::der::root(bytes)?.children()?;
    if fields
        .first()
        .is_some_and(|field| field.tag == 2 && field.integer().ok() == Some(3))
        && fields.get(1).is_some_and(|field| field.tag == 0x30)
    {
        let encrypted = kdf::pkcs12(bytes, password.as_bytes())?;
        let parsed = Pkcs12::from_der(bytes)
            .and_then(|bundle| bundle.parse2(password))
            .map_err(|_| {
                anyhow::anyhow!("incorrect passphrase or invalid PFX integrity protection")
            })?;
        let key = parsed
            .pkey
            .ok_or_else(|| anyhow::anyhow!("PFX has no private key"))?;
        let mut chain = vec![
            parsed
                .cert
                .ok_or_else(|| anyhow::anyhow!("PFX has no matching certificate"))?,
        ];
        if let Some(ca) = parsed.ca {
            chain.extend(ca);
        }
        return Ok((key, encrypted, Some(chain)));
    }
    if fields.first().is_some_and(|field| field.tag == 0x30) {
        kdf::encrypted_pkcs8(bytes, &mut kdf::Budget::default())?;
        return Ok((
            PKey::private_key_from_pkcs8_passphrase(bytes, password.as_bytes()).map_err(|_| {
                anyhow::anyhow!("incorrect passphrase or invalid encrypted PKCS#8 key")
            })?,
            true,
            None,
        ));
    }
    let key = PKey::private_key_from_der(bytes)
        .or_else(|_| PKey::private_key_from_pkcs8(bytes))
        .map_err(|_| anyhow::anyhow!("unsupported or invalid DER private key"))?;
    Ok((key, false, None))
}
pub(crate) fn csr(key: &PKey<Private>, subject: Option<&str>) -> anyhow::Result<String> {
    let subject = subject.unwrap_or("firemage-client");
    firemage_managed_identity_types::ensure_identity_text(subject, 64, "CSR common name")?;
    anyhow::ensure!(!subject.is_empty(), "CSR common name is required");
    let result = || -> Result<Vec<u8>, openssl::error::ErrorStack> {
        let mut name = X509NameBuilder::new()?;
        name.append_entry_by_text("CN", subject)?;
        let mut request = X509Req::builder()?;
        request.set_subject_name(&name.build())?;
        request.set_pubkey(key)?;
        request.sign(
            key,
            if key.id() == openssl::pkey::Id::ED25519 {
                MessageDigest::null()
            } else {
                MessageDigest::sha256()
            },
        )?;
        request.build().to_pem()
    };
    String::from_utf8(result().map_err(|_| anyhow::anyhow!("CSR generation failed"))?)
        .map_err(|_| anyhow::anyhow!("CSR encoding failed"))
}
