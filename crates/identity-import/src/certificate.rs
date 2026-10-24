use firemage_managed_identity_types::CertificateInfo;
use openssl::{
    pkey::{PKey, Private},
    x509::X509,
};
use ssh_key::{Certificate, HashAlg, PublicKey, certificate::CertType};
use x509_parser::prelude::*;

pub(crate) fn ssh(bytes: &[u8], public: &PublicKey) -> anyhow::Result<(CertificateInfo, String)> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("SSH certificate must be OpenSSH public text"))?;
    let cert = Certificate::from_openssh(text)
        .map_err(|_| anyhow::anyhow!("invalid OpenSSH certificate"))?;
    anyhow::ensure!(
        cert.cert_type() == CertType::User,
        "SSH authentication requires a user certificate; host certificates belong under Server trust"
    );
    anyhow::ensure!(
        cert.public_key() == public.key_data(),
        "certificate does not match this private key"
    );
    anyhow::ensure!(
        cert.critical_options().is_empty(),
        "SSH certificate contains unsupported critical options; import a certificate without critical options"
    );
    cert.verify_signature()
        .map_err(|_| anyhow::anyhow!("SSH certificate signature is invalid"))?;
    let algorithm = cert.signature().algorithm().to_string();
    anyhow::ensure!(
        !matches!(algorithm.as_str(), "ssh-rsa" | "ssh-dss"),
        "SSH certificate uses an unsupported SHA-1 signature"
    );
    firemage_managed_identity_types::ensure_identity_text(
        cert.key_id(),
        256,
        "SSH certificate key ID",
    )?;
    anyhow::ensure!(
        cert.valid_principals().len() <= 128,
        "SSH certificate has more than 128 principals"
    );
    for principal in cert.valid_principals() {
        firemage_managed_identity_types::ensure_identity_text(
            principal,
            256,
            "SSH certificate principal",
        )?;
        anyhow::ensure!(
            !principal.is_empty(),
            "SSH certificate principal must not be empty"
        );
    }
    let info = CertificateInfo {
        kind: "ssh_user".into(),
        subject: cert.key_id().to_owned(),
        issuer: cert
            .signature_key()
            .fingerprint(HashAlg::Sha256)
            .to_string(),
        serial: cert.serial().to_string(),
        valid_after: i64::try_from(cert.valid_after()).unwrap_or(i64::MAX),
        valid_before: i64::try_from(cert.valid_before()).unwrap_or(i64::MAX),
        principals: cert.valid_principals().to_vec(),
        critical_options: vec![],
    };
    anyhow::ensure!(
        info.valid_after < info.valid_before,
        "certificate validity interval is empty"
    );
    Ok((
        info,
        cert.to_openssh()
            .map_err(|_| anyhow::anyhow!("cannot encode public certificate"))?,
    ))
}
pub(crate) fn tls(bytes: &[u8], key: &PKey<Private>) -> anyhow::Result<(CertificateInfo, String)> {
    let certificates = if bytes.starts_with(b"-----BEGIN CERTIFICATE-----") {
        anyhow::ensure!(
            bytes
                .windows(b"-----BEGIN CERTIFICATE-----".len())
                .filter(|part| *part == b"-----BEGIN CERTIFICATE-----")
                .count()
                <= 32,
            "certificate chain exceeds 32 certificates"
        );
        X509::stack_from_pem(bytes).map_err(|_| anyhow::anyhow!("invalid PEM certificate chain"))?
    } else {
        vec![X509::from_der(bytes).map_err(|_| anyhow::anyhow!("invalid DER certificate"))?]
    };
    tls_chain(&certificates, key)
}
pub(crate) fn tls_chain(
    chain: &[X509],
    key: &PKey<Private>,
) -> anyhow::Result<(CertificateInfo, String)> {
    anyhow::ensure!(
        !chain.is_empty() && chain.len() <= 32,
        "client certificate chain must contain 1 to 32 certificates"
    );
    let leaf = &chain[0];
    let public = leaf
        .public_key()
        .map_err(|_| anyhow::anyhow!("invalid certificate public key"))?;
    anyhow::ensure!(
        key.public_eq(&public),
        "client certificate does not match this private key"
    );
    let der = leaf
        .to_der()
        .map_err(|_| anyhow::anyhow!("invalid certificate"))?;
    let (_, parsed) = X509Certificate::from_der(&der)
        .map_err(|_| anyhow::anyhow!("invalid certificate structure"))?;
    anyhow::ensure!(
        !parsed.is_ca(),
        "a CA certificate cannot be used as a client identity"
    );
    if let Some(usage) = parsed
        .key_usage()
        .map_err(|_| anyhow::anyhow!("invalid certificate key usage"))?
    {
        anyhow::ensure!(
            usage.value.digital_signature(),
            "client certificate does not permit digital signatures"
        );
    }
    if let Some(usage) = parsed
        .extended_key_usage()
        .map_err(|_| anyhow::anyhow!("invalid certificate extended key usage"))?
    {
        anyhow::ensure!(
            usage.value.client_auth || usage.value.any,
            "certificate does not permit TLS client authentication"
        );
    }
    ensure_extensions(&parsed)?;
    let mut valid_after = parsed.validity().not_before.timestamp();
    let mut valid_before = parsed.validity().not_after.timestamp();
    for (index, pair) in chain.windows(2).enumerate() {
        anyhow::ensure!(
            pair[0].issuer_name().to_der().ok() == pair[1].subject_name().to_der().ok(),
            "certificate chain must be ordered from client certificate to issuer"
        );
        let issuer = pair[1]
            .public_key()
            .map_err(|_| anyhow::anyhow!("invalid issuer key"))?;
        anyhow::ensure!(
            pair[0].verify(&issuer).unwrap_or(false),
            "certificate chain signature does not match its issuer"
        );
        let issuer_der = pair[1]
            .to_der()
            .map_err(|_| anyhow::anyhow!("invalid issuer certificate"))?;
        let (_, issuer) = X509Certificate::from_der(&issuer_der)
            .map_err(|_| anyhow::anyhow!("invalid issuer certificate"))?;
        ensure_extensions(&issuer)?;
        anyhow::ensure!(issuer.is_ca(), "issuer certificate is not a CA");
        if let Some(basic) = issuer
            .basic_constraints()
            .map_err(|_| anyhow::anyhow!("invalid issuer constraints"))?
        {
            let subordinate_cas = chain[1..=index]
                .iter()
                .filter(|certificate| {
                    certificate.subject_name().to_der().ok()
                        != certificate.issuer_name().to_der().ok()
                })
                .count();
            anyhow::ensure!(
                basic
                    .value
                    .path_len_constraint
                    .is_none_or(|limit| subordinate_cas <= limit as usize),
                "certificate chain exceeds an issuer path-length constraint"
            );
        }
        if let Some(usage) = issuer
            .extended_key_usage()
            .map_err(|_| anyhow::anyhow!("invalid issuer extended key usage"))?
        {
            anyhow::ensure!(
                usage.value.client_auth || usage.value.any,
                "issuer constraints do not permit TLS client authentication"
            );
        }
        valid_after = valid_after.max(issuer.validity().not_before.timestamp());
        valid_before = valid_before.min(issuer.validity().not_after.timestamp());
        if let Some(usage) = issuer
            .key_usage()
            .map_err(|_| anyhow::anyhow!("invalid issuer usage"))?
        {
            anyhow::ensure!(
                usage.value.key_cert_sign(),
                "issuer does not permit signing certificates"
            );
        }
    }
    let info = CertificateInfo {
        kind: "x509_client".into(),
        subject: parsed.subject().to_string(),
        issuer: parsed.issuer().to_string(),
        serial: parsed.raw_serial_as_string(),
        valid_after,
        valid_before,
        principals: vec![],
        critical_options: vec![],
    };
    anyhow::ensure!(
        info.valid_after < info.valid_before,
        "certificate validity interval is empty"
    );
    let mut pem = String::new();
    for certificate in chain {
        pem.push_str(
            std::str::from_utf8(
                &certificate
                    .to_pem()
                    .map_err(|_| anyhow::anyhow!("certificate encoding failed"))?,
            )
            .map_err(|_| anyhow::anyhow!("certificate encoding failed"))?,
        );
    }
    Ok((info, pem))
}

fn ensure_extensions(certificate: &X509Certificate<'_>) -> anyhow::Result<()> {
    certificate
        .extensions_map()
        .map_err(|_| anyhow::anyhow!("certificate contains duplicate extensions"))?;
    for extension in certificate.extensions() {
        if !extension.critical {
            continue;
        }
        anyhow::ensure!(
            matches!(
                extension.parsed_extension(),
                ParsedExtension::BasicConstraints(_)
                    | ParsedExtension::KeyUsage(_)
                    | ParsedExtension::ExtendedKeyUsage(_)
                    | ParsedExtension::SubjectAlternativeName(_)
            ),
            "certificate contains a critical constraint this importer cannot enforce"
        );
    }
    Ok(())
}
