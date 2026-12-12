//! Throwaway certificates for the session server, fixture origins and client identities.

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};

/// A certificate and its PKCS#8 key, as PEM and DER.
#[derive(Debug, Clone)]
pub struct Issued {
    pub certificate_pem: String,
    pub key_pem: String,
    pub certificate_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

impl Issued {
    fn new(certificate: &rcgen::Certificate, key: &KeyPair) -> Self {
        Self {
            certificate_pem: certificate.pem(),
            key_pem: key.serialize_pem(),
            certificate_der: certificate.der().to_vec(),
            key_der: key.serialize_der(),
        }
    }
}

/// A self-signed server certificate; IP-shaped names become IP subject alternative names.
pub fn self_signed(names: &[&str]) -> anyhow::Result<Issued> {
    let key = KeyPair::generate()?;
    let certificate = leaf(names, ExtendedKeyUsagePurpose::ServerAuth)?.self_signed(&key)?;
    Ok(Issued::new(&certificate, &key))
}

/// A private CA that issues server or client certificates for one scenario.
pub struct Authority {
    certificate: rcgen::Certificate,
    key: KeyPair,
}

impl Authority {
    pub fn new(name: &str) -> anyhow::Result<Self> {
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::new(Vec::<String>::new())?;
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        Ok(Self {
            certificate: params.self_signed(&key)?,
            key,
        })
    }

    pub fn certificate_pem(&self) -> String {
        self.certificate.pem()
    }

    pub fn certificate_der(&self) -> Vec<u8> {
        self.certificate.der().to_vec()
    }

    /// A server (`client = false`) or client certificate for `names`, signed by this CA.
    pub fn issue(&self, names: &[&str], client: bool) -> anyhow::Result<Issued> {
        let key = KeyPair::generate()?;
        let purpose = if client {
            ExtendedKeyUsagePurpose::ClientAuth
        } else {
            ExtendedKeyUsagePurpose::ServerAuth
        };
        let certificate = leaf(names, purpose)?.signed_by(&key, &self.certificate, &self.key)?;
        Ok(Issued::new(&certificate, &key))
    }
}

fn leaf(names: &[&str], purpose: ExtendedKeyUsagePurpose) -> anyhow::Result<CertificateParams> {
    let mut params = CertificateParams::new(
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>(),
    )?;
    if let Some(name) = names.first() {
        params.distinguished_name.push(DnType::CommonName, *name);
    }
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![purpose];
    Ok(params)
}
