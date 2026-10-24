use openssl::{
    asn1::Asn1Time,
    ec::{EcGroup, EcKey},
    hash::MessageDigest,
    nid::Nid,
    pkey::{HasPublic, PKey, PKeyRef, Private},
    x509::{
        X509, X509NameBuilder,
        extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName},
    },
};

pub struct Authority {
    pub key: PKey<Private>,
    pub certificate: X509,
}
pub fn key() -> anyhow::Result<PKey<Private>> {
    Ok(PKey::from_ec_key(EcKey::generate(
        EcGroup::from_curve_name(Nid::X9_62_PRIME256V1)?.as_ref(),
    )?)?)
}
impl Authority {
    pub fn new() -> anyhow::Result<Self> {
        let key = key()?;
        let certificate = issue(&key, &key, None, 1, false)?;
        Ok(Self { key, certificate })
    }
    pub fn issue<T: HasPublic>(
        &self,
        key: &PKeyRef<T>,
        serial: u32,
        client: bool,
    ) -> anyhow::Result<X509> {
        issue(key, &self.key, Some(self), serial, client)
    }
    pub fn chain(&self, certificate: &X509) -> anyhow::Result<Vec<u8>> {
        Ok([certificate.to_pem()?, self.certificate.to_pem()?].concat())
    }
}
fn issue<T: HasPublic>(
    key: &PKeyRef<T>,
    signer: &PKeyRef<Private>,
    authority: Option<&Authority>,
    serial: u32,
    client: bool,
) -> anyhow::Result<X509> {
    let mut name = X509NameBuilder::new()?;
    name.append_entry_by_text("CN", "localhost")?;
    let name = name.build();
    let mut builder = X509::builder()?;
    builder.set_version(2)?;
    builder.set_subject_name(&name)?;
    builder.set_issuer_name(authority.map_or(&*name, |ca| ca.certificate.subject_name()))?;
    builder.set_pubkey(key)?;
    builder.set_serial_number(
        openssl::bn::BigNum::from_u32(serial)?
            .to_asn1_integer()?
            .as_ref(),
    )?;
    builder.set_not_before(Asn1Time::days_from_now(0)?.as_ref())?;
    builder.set_not_after(Asn1Time::days_from_now(1)?.as_ref())?;
    if authority.is_none() {
        builder.append_extension(BasicConstraints::new().critical().ca().build()?)?;
        builder.append_extension(KeyUsage::new().critical().key_cert_sign().build()?)?;
    } else {
        builder.append_extension(BasicConstraints::new().critical().build()?)?;
        builder.append_extension(KeyUsage::new().critical().digital_signature().build()?)?;
        let mut usage = ExtendedKeyUsage::new();
        if client {
            usage.client_auth();
        } else {
            usage.server_auth();
        }
        builder.append_extension(usage.build()?)?;
        builder.append_extension(
            SubjectAlternativeName::new()
                .dns("localhost")
                .ip("127.0.0.1")
                .build(
                    &builder.x509v3_context(authority.map(|ca| ca.certificate.as_ref()), None),
                )?,
        )?;
    }
    builder.sign(signer, MessageDigest::sha256())?;
    Ok(builder.build())
}
