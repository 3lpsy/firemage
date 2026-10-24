use anyhow::{Result, anyhow, ensure};
use ml_kem::{
    Kem, KeyExport, MlKem768,
    kem::{Decapsulate, DecapsulationKey},
};
use ring::{agreement, rand::SystemRandom};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub(crate) struct Curve {
    private: agreement::EphemeralPrivateKey,
    kem: Option<DecapsulationKey<MlKem768>>,
}
impl Curve {
    pub(crate) fn generate(hybrid: bool) -> Result<(Self, Vec<u8>)> {
        let private =
            agreement::EphemeralPrivateKey::generate(&agreement::X25519, &SystemRandom::new())
                .map_err(|_| anyhow!("SSH X25519 key generation failed"))?;
        let public = private
            .compute_public_key()
            .map_err(|_| anyhow!("SSH X25519 public key failed"))?;
        let mut bytes = Vec::new();
        let kem = if hybrid {
            let (secret, key) = MlKem768::generate_keypair_from_rng(&mut rand10::rng());
            bytes.extend_from_slice(&key.to_bytes());
            Some(secret)
        } else {
            None
        };
        bytes.extend_from_slice(public.as_ref());
        Ok((Self { private, kem }, bytes))
    }
    pub(crate) fn shared(self, remote: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let hybrid = self.kem.is_some();
        ensure!(
            remote.len() == if hybrid { 1120 } else { 32 },
            "invalid SSH ephemeral key length"
        );
        let offset = if hybrid { 1088 } else { 0 };
        let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, &remote[offset..]);
        // ring rejects noncontributory, low-order points during agreement.
        let shared =
            agreement::agree_ephemeral(self.private, &peer, |bytes| Zeroizing::new(bytes.to_vec()))
                .map_err(|_| anyhow!("invalid SSH X25519 peer key"))?;
        let mut encoded = Zeroizing::new(Vec::new());
        if let Some(kem) = self.kem {
            let ciphertext = ml_kem::Ciphertext::<MlKem768>::try_from(&remote[..1088])
                .map_err(|_| anyhow!("invalid SSH ML-KEM ciphertext"))?;
            let mut quantum = kem.decapsulate(&ciphertext);
            let mut digest = Sha256::new();
            digest.update(quantum.as_slice());
            digest.update(shared.as_slice());
            let combined = Zeroizing::new(digest.finalize().to_vec());
            zeroize::Zeroize::zeroize(quantum.as_mut_slice());
            crate::wire::string(&mut encoded, &combined);
        } else {
            crate::wire::mpint(&mut encoded, &shared);
        }
        Ok(encoded)
    }
}
