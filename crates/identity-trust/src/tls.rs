use crate::ValidatedTrust;
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use firemage_managed_identity_types::TlsRootsMode;
use openssl::x509::X509;
use sha2::{Digest, Sha256};
use x509_parser::extensions::ParsedExtension;

pub(super) fn validate(mode: TlsRootsMode, bytes: &[u8]) -> anyhow::Result<ValidatedTrust> {
    let mut result = ValidatedTrust {
        canonical: vec![],
        fingerprints: vec![],
        ssh_keys: vec![],
    };
    if bytes.is_empty() {
        firemage_errors::ensure_valid!(
            mode == TlsRootsMode::SystemAndProvided,
            "custom TLS trust requires at least one CA certificate"
        );
        return Ok(result);
    }
    let certificates = X509::stack_from_pem(bytes)
        .or_else(|_| X509::from_der(bytes).map(|cert| vec![cert]))
        .map_err(|_| {
            firemage_errors::invalid!("TLS trust must contain PEM or DER CA certificates")
        })?;
    firemage_errors::ensure_valid!(
        !certificates.is_empty() && certificates.len() <= 32,
        "TLS trust requires 1 to 32 CA certificates"
    );
    for certificate in certificates {
        let der = certificate.to_der()?;
        let (_, parsed) = x509_parser::parse_x509_certificate(&der)
            .map_err(|_| firemage_errors::invalid!("invalid TLS CA certificate"))?;
        firemage_errors::ensure_valid!(
            parsed
                .basic_constraints()?
                .is_some_and(|value| value.value.ca),
            "TLS trust contains a certificate that is not a CA"
        );
        firemage_errors::ensure_valid!(
            parsed
                .key_usage()?
                .is_none_or(|value| value.value.key_cert_sign()),
            "TLS CA key usage does not permit certificate signing"
        );
        for extension in parsed.extensions() {
            firemage_errors::ensure_valid!(
                !extension.critical
                    || matches!(
                        extension.parsed_extension(),
                        ParsedExtension::BasicConstraints(_)
                            | ParsedExtension::KeyUsage(_)
                            | ParsedExtension::NameConstraints(_)
                            | ParsedExtension::SubjectAlternativeName(_)
                    ),
                "TLS CA contains an unsupported critical extension"
            );
        }
        let fingerprint = format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(&der)));
        if result.fingerprints.contains(&fingerprint) {
            continue;
        }
        result.fingerprints.push(fingerprint);
        result.canonical.extend(certificate.to_pem()?);
    }
    Ok(result)
}
