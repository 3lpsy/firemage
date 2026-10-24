use crate::{KeyLoad, Target};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio_rustls::rustls::{
    self,
    client::ResolvesClientCert,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    sign::{CertifiedKey, Signer, SigningKey},
};

pub(crate) struct Identity {
    certified: Arc<CertifiedKey>,
    validity: Validity,
    system_roots: rustls::RootCertStore,
}
impl Identity {
    pub fn parse(input: &KeyLoad, system_roots_pem: &str) -> anyhow::Result<Self> {
        input.validate()?;
        anyhow::ensure!(
            system_roots_pem.len() <= 1024 * 1024,
            "system TLS roots exceed 1 MiB"
        );
        let mut system_roots = rustls::RootCertStore::empty();
        for certificate in CertificateDer::pem_slice_iter(system_roots_pem.as_bytes()) {
            system_roots.add(certificate?)?;
        }
        let certificate = CertificateDer::pem_slice_iter(input.certificate_pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()?;
        anyhow::ensure!(
            !certificate.is_empty() && certificate.len() <= 32,
            "TLS identity requires 1 to 32 certificates"
        );
        let mut validity = Validity {
            after: i64::MIN,
            before: i64::MAX,
        };
        for certificate in &certificate {
            let (_, parsed) = x509_parser::parse_x509_certificate(certificate.as_ref())
                .map_err(|_| anyhow::anyhow!("invalid TLS certificate"))?;
            validity.after = validity.after.max(parsed.validity().not_before.timestamp());
            validity.before = validity.before.min(parsed.validity().not_after.timestamp());
        }
        anyhow::ensure!(
            validity.is_current(),
            "TLS client certificate is outside its validity period"
        );
        let key = PrivateKeyDer::pem_slice_iter(input.private_key_pem.expose().as_bytes())
            .next()
            .transpose()?
            .ok_or_else(|| anyhow::anyhow!("TLS private key is missing"))?;
        let signing = rustls::crypto::ring::sign::any_supported_type(&key)
            .map_err(|_| anyhow::anyhow!("TLS key algorithm is unsupported"))?;
        let certified = CertifiedKey::new(certificate, signing);
        certified
            .keys_match()
            .map_err(|_| anyhow::anyhow!("TLS certificate does not match its private key"))?;
        Ok(Self {
            certified: Arc::new(certified),
            validity,
            system_roots,
        })
    }
    pub fn configuration(
        &self,
        target: &Target,
    ) -> anyhow::Result<(Arc<rustls::ClientConfig>, Arc<Proof>)> {
        target.validate()?;
        let mut roots = rustls::RootCertStore::empty();
        if target.roots_mode == firemage_managed_identity_types::TlsRootsMode::SystemAndProvided {
            roots = self.system_roots.clone();
        }
        for certificate in CertificateDer::pem_slice_iter(target.roots_pem.as_bytes()) {
            roots.add(certificate?)?;
        }
        anyhow::ensure!(!roots.is_empty(), "TLS server trust is empty");
        let proof = Arc::new(Proof::default());
        let certified = CertifiedKey::new(
            self.certified.cert.clone(),
            Arc::new(ObservedKey {
                key: self.certified.key.clone(),
                proof: proof.clone(),
                validity: self.validity,
            }),
        );
        let resolver = Arc::new(Resolver {
            key: Arc::new(certified),
            proof: proof.clone(),
        });
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_client_cert_resolver(resolver);
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        config.resumption = rustls::client::Resumption::disabled();
        config.enable_early_data = false;
        Ok((Arc::new(config), proof))
    }
}
#[derive(Debug, Default)]
pub(crate) struct Proof {
    selected: AtomicBool,
    signed: AtomicBool,
}
impl Proof {
    pub fn is_authenticated(&self) -> bool {
        self.selected.load(Ordering::Acquire) && self.signed.load(Ordering::Acquire)
    }
}
#[derive(Debug)]
struct Resolver {
    key: Arc<CertifiedKey>,
    proof: Arc<Proof>,
}
impl ResolvesClientCert for Resolver {
    fn resolve(
        &self,
        _hints: &[&[u8]],
        schemes: &[rustls::SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        self.key.key.choose_scheme(schemes)?;
        self.proof.selected.store(true, Ordering::Release);
        Some(self.key.clone())
    }
    fn has_certs(&self) -> bool {
        true
    }
}
#[derive(Debug)]
struct ObservedKey {
    validity: Validity,
    key: Arc<dyn SigningKey>,
    proof: Arc<Proof>,
}
impl SigningKey for ObservedKey {
    fn choose_scheme(&self, schemes: &[rustls::SignatureScheme]) -> Option<Box<dyn Signer>> {
        if !self.validity.is_current() {
            return None;
        }
        Some(Box::new(ObservedSigner {
            validity: self.validity,
            signer: self.key.choose_scheme(schemes)?,
            proof: self.proof.clone(),
        }))
    }
    fn public_key(&self) -> Option<rustls::pki_types::SubjectPublicKeyInfoDer<'_>> {
        self.key.public_key()
    }
    fn algorithm(&self) -> rustls::SignatureAlgorithm {
        self.key.algorithm()
    }
}
#[derive(Debug)]
struct ObservedSigner {
    validity: Validity,
    signer: Box<dyn Signer>,
    proof: Arc<Proof>,
}
impl Signer for ObservedSigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        if !self.validity.is_current() {
            return Err(rustls::Error::General(
                "TLS client certificate is outside its validity period".into(),
            ));
        }
        let signature = self.signer.sign(message)?;
        self.proof.signed.store(true, Ordering::Release);
        Ok(signature)
    }
    fn scheme(&self) -> rustls::SignatureScheme {
        self.signer.scheme()
    }
}

#[derive(Clone, Copy, Debug)]
struct Validity {
    after: i64,
    before: i64,
}
impl Validity {
    fn is_current(self) -> bool {
        unix_seconds()
            .is_some_and(|now| now >= self.after.max(0) as u64 && now < self.before.max(0) as u64)
    }
}

fn unix_seconds() -> Option<u64> {
    #[cfg(test)]
    if let Some(now) = tests::NOW.get() {
        return Some(now);
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|now| now.as_secs())
}

#[cfg(test)]
#[path = "identity/tests.rs"]
mod tests;
