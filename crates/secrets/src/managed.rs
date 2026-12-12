use crate::Vault;
use chacha20poly1305::{
    XNonce,
    aead::{Aead, Payload},
};
use firemage_managed_identity_types::{
    IdentityPurpose, MAX_INTERNAL_MATERIAL_BYTES, ensure_identity_id,
};
use rand::RngCore;
use zeroize::Zeroizing;

/// Ciphertext prepared for one immutable identity revision, never a general secret value.
pub struct SealedIdentityMaterial(String);
impl SealedIdentityMaterial {
    pub fn into_ciphertext(self) -> String {
        self.0
    }
}
impl std::fmt::Debug for SealedIdentityMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SealedIdentityMaterial(<redacted>)")
    }
}
impl Vault {
    pub fn seal_identity_material(
        &self,
        owner: &str,
        identity: &str,
        revision: u64,
        purpose: IdentityPurpose,
        bytes: &[u8],
    ) -> anyhow::Result<SealedIdentityMaterial> {
        ensure_context(owner, identity, revision)?;
        firemage_errors::ensure_valid!(
            !bytes.is_empty() && bytes.len() <= MAX_INTERNAL_MATERIAL_BYTES,
            "protected credential material exceeds its storage limit"
        );
        let mut nonce = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let aad = associated_data(owner, identity, revision, purpose);
        let ciphertext = self
            .cipher()
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: bytes,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("credential encryption failed"))?;
        Ok(SealedIdentityMaterial(format!(
            "identity-v1:{}:{}",
            hex::encode(nonce),
            hex::encode(ciphertext)
        )))
    }
    /// Only the managed identity service uses this path; it implements no SecretResolver.
    pub async fn open_identity_material(
        &self,
        owner: &str,
        identity: &str,
        revision: u64,
        purpose: IdentityPurpose,
    ) -> anyhow::Result<Zeroizing<Vec<u8>>> {
        ensure_context(owner, identity, revision)?;
        let row = firemage_queries::identity_material(&self.db, owner, identity, revision, purpose)
            .await?;
        self.decrypt_identity_material(owner, identity, revision, purpose, &row.ciphertext)
    }
    pub(crate) fn decrypt_identity_material(
        &self,
        owner: &str,
        identity: &str,
        revision: u64,
        purpose: IdentityPurpose,
        encoded: &str,
    ) -> anyhow::Result<Zeroizing<Vec<u8>>> {
        ensure_context(owner, identity, revision)?;
        let fail = || {
            anyhow::anyhow!(
                "credential decryption failed; material does not match its owner, purpose or revision"
            )
        };
        anyhow::ensure!(
            encoded.len() <= MAX_INTERNAL_MATERIAL_BYTES * 2 + 256,
            "credential ciphertext exceeds its storage limit"
        );
        let mut parts = encoded.split(':');
        anyhow::ensure!(
            parts.next() == Some("identity-v1"),
            "unsupported credential encryption version"
        );
        let nonce = hex::decode(parts.next().ok_or_else(fail)?).map_err(|_| fail())?;
        let ciphertext = hex::decode(parts.next().ok_or_else(fail)?).map_err(|_| fail())?;
        anyhow::ensure!(
            parts.next().is_none() && nonce.len() == 24,
            "invalid credential encryption envelope"
        );
        let aad = associated_data(owner, identity, revision, purpose);
        let plain = Zeroizing::new(
            self.cipher()
                .decrypt(
                    XNonce::from_slice(&nonce),
                    Payload {
                        msg: &ciphertext,
                        aad: aad.as_bytes(),
                    },
                )
                .map_err(|_| fail())?,
        );
        anyhow::ensure!(
            !plain.is_empty() && plain.len() <= MAX_INTERNAL_MATERIAL_BYTES,
            "invalid credential material size"
        );
        Ok(plain)
    }
}
fn ensure_context(owner: &str, identity: &str, revision: u64) -> anyhow::Result<()> {
    ensure_identity_id(owner)?;
    ensure_identity_id(identity)?;
    anyhow::ensure!(
        revision > 0 && revision <= i64::MAX as u64,
        "invalid credential revision"
    );
    Ok(())
}
fn associated_data(owner: &str, identity: &str, revision: u64, purpose: IdentityPurpose) -> String {
    format!(
        "firemage-managed-material-v1\0{owner}\0{identity}\0{revision}\0{}",
        purpose.as_str()
    )
}
