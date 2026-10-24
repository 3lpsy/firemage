use firemage_managed_identity_types::KeyAlgorithm;
use openssl::{
    bn::BigNumContext,
    ec::{EcGroup, EcKey},
    nid::Nid,
    pkey::{Id, PKey, Private},
    rsa::Rsa,
};
use ssh_key::{
    Mpint, PrivateKey,
    private::{EcdsaKeypair, Ed25519Keypair, KeypairData, RsaKeypair, RsaPrivateKey},
    public::RsaPublicKey,
};
use zeroize::Zeroizing;

pub(crate) fn generate(algorithm: KeyAlgorithm) -> anyhow::Result<PKey<Private>> {
    let result = match algorithm {
        KeyAlgorithm::Ed25519 => PKey::generate_ed25519(),
        KeyAlgorithm::Rsa3072 => Rsa::generate(3072).and_then(PKey::from_rsa),
        KeyAlgorithm::Rsa4096 => Rsa::generate(4096).and_then(PKey::from_rsa),
        algorithm => {
            let nid = match algorithm {
                KeyAlgorithm::EcdsaP256 => Nid::X9_62_PRIME256V1,
                KeyAlgorithm::EcdsaP384 => Nid::SECP384R1,
                KeyAlgorithm::EcdsaP521 => Nid::SECP521R1,
                _ => unreachable!(),
            };
            EcGroup::from_curve_name(nid)
                .and_then(|group| EcKey::generate(&group))
                .and_then(PKey::from_ec_key)
        }
    };
    result.map_err(|_| anyhow::anyhow!("key generation failed"))
}
pub(crate) fn algorithm(key: &PKey<Private>, tls: bool) -> anyhow::Result<String> {
    match key.id() {
        Id::ED25519 => Ok("Ed25519".into()),
        Id::RSA => {
            let maximum = if tls { 8192 } else { 4096 };
            anyhow::ensure!(
                (2048..=maximum).contains(&key.bits()),
                "RSA keys for this purpose must contain 2048 to {maximum} bits"
            );
            let rsa = key.rsa().map_err(|_| anyhow::anyhow!("invalid RSA key"))?;
            anyhow::ensure!(
                rsa.check_key().unwrap_or(false),
                "RSA private components are invalid"
            );
            Ok(format!("RSA {}", key.bits()))
        }
        Id::EC => {
            let ec = key
                .ec_key()
                .map_err(|_| anyhow::anyhow!("invalid EC key"))?;
            let name = match ec.group().curve_name() {
                Some(Nid::X9_62_PRIME256V1) => "ECDSA P-256",
                Some(Nid::SECP384R1) => "ECDSA P-384",
                Some(Nid::SECP521R1) if !tls => "ECDSA P-521",
                _ => anyhow::bail!("unsupported EC curve for this credential purpose"),
            };
            ec.check_key()
                .map_err(|_| anyhow::anyhow!("EC private and public keys do not match"))?;
            Ok(name.into())
        }
        _ => anyhow::bail!(
            "unsupported private key algorithm; use Ed25519, RSA or a supported ECDSA curve"
        ),
    }
}
pub(crate) fn openssh(key: &PKey<Private>) -> anyhow::Result<PrivateKey> {
    algorithm(key, false)?;
    let data = match key.id() {
        Id::ED25519 => {
            let seed = Zeroizing::new(
                key.raw_private_key()
                    .map_err(|_| anyhow::anyhow!("invalid Ed25519 key"))?,
            );
            let seed: &[u8; 32] = seed
                .as_slice()
                .try_into()
                .map_err(|_| anyhow::anyhow!("invalid Ed25519 seed"))?;
            KeypairData::Ed25519(Ed25519Keypair::from_seed(seed))
        }
        Id::RSA => {
            let rsa = key.rsa().map_err(|_| anyhow::anyhow!("invalid RSA key"))?;
            anyhow::ensure!(
                rsa.check_key().unwrap_or(false),
                "RSA private components are invalid"
            );
            let mpint = |number: Option<&openssl::bn::BigNumRef>| -> anyhow::Result<Mpint> {
                Mpint::from_positive_bytes(&Zeroizing::new(
                    number
                        .ok_or_else(|| anyhow::anyhow!("incomplete RSA private key"))?
                        .to_vec(),
                ))
                .map_err(|_| anyhow::anyhow!("invalid RSA component"))
            };
            KeypairData::Rsa(RsaKeypair {
                public: RsaPublicKey {
                    n: mpint(Some(rsa.n()))?,
                    e: mpint(Some(rsa.e()))?,
                },
                private: RsaPrivateKey {
                    d: mpint(Some(rsa.d()))?,
                    iqmp: mpint(rsa.iqmp())?,
                    p: mpint(rsa.p())?,
                    q: mpint(rsa.q())?,
                },
            })
        }
        Id::EC => {
            let ec = key
                .ec_key()
                .map_err(|_| anyhow::anyhow!("invalid EC key"))?;
            let width = match ec.group().curve_name() {
                Some(Nid::X9_62_PRIME256V1) => 32,
                Some(Nid::SECP384R1) => 48,
                Some(Nid::SECP521R1) => 66,
                _ => anyhow::bail!("unsupported EC curve"),
            };
            let scalar = Zeroizing::new(
                ec.private_key()
                    .to_vec_padded(width)
                    .map_err(|_| anyhow::anyhow!("invalid EC private key"))?,
            );
            let invalid = |_| anyhow::anyhow!("invalid EC private key");
            KeypairData::Ecdsa(match width {
                32 => {
                    let private = p256::SecretKey::from_slice(&scalar).map_err(invalid)?;
                    EcdsaKeypair::NistP256 {
                        public: private.public_key().into(),
                        private: private.into(),
                    }
                }
                48 => {
                    let private = p384::SecretKey::from_slice(&scalar).map_err(invalid)?;
                    EcdsaKeypair::NistP384 {
                        public: private.public_key().into(),
                        private: private.into(),
                    }
                }
                _ => {
                    let private = p521::SecretKey::from_slice(&scalar).map_err(invalid)?;
                    EcdsaKeypair::NistP521 {
                        public: private.public_key().into(),
                        private: private.into(),
                    }
                }
            })
        }
        _ => anyhow::bail!("unsupported SSH key algorithm"),
    };
    PrivateKey::new(data, "").map_err(|_| anyhow::anyhow!("SSH key conversion failed"))
}
pub(crate) fn ensure_ssh_rsa(key: &RsaKeypair) -> anyhow::Result<()> {
    let number = |value: &Mpint| {
        openssl::bn::BigNum::from_slice(value.as_positive_bytes().unwrap_or_default())
    };
    let result = || -> Result<bool, openssl::error::ErrorStack> {
        let p = number(&key.private.p)?;
        let q = number(&key.private.q)?;
        let mut inverse = openssl::bn::BigNum::new()?;
        let mut context = BigNumContext::new()?;
        inverse.mod_inverse(&q, &p, &mut context)?;
        if inverse != number(&key.private.iqmp)? {
            return Ok(false);
        }
        let key = openssl::rsa::RsaPrivateKeyBuilder::new(
            number(&key.public.n)?,
            number(&key.public.e)?,
            number(&key.private.d)?,
        )?
        .set_factors(number(&key.private.p)?, number(&key.private.q)?)?
        .build();
        key.check_key()
    };
    anyhow::ensure!(
        result().unwrap_or(false),
        "RSA private components are invalid"
    );
    Ok(())
}
