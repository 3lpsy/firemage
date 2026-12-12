use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use firemage_queries::DatabaseConnection;
use firemage_wire::SecretMetadata;
use rand::RngCore;
use std::{path::Path, sync::Arc};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Vault {
    pub(crate) db: DatabaseConnection,
    key: Arc<Zeroizing<[u8; 32]>>,
    pub(crate) remote: Arc<crate::RemoteState>,
    pub(crate) direct_owner: bool,
}
impl Vault {
    pub async fn new(db: DatabaseConnection, data_dir: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            db,
            key: Arc::new(crate::key::load(data_dir)?),
            remote: Arc::new(crate::RemoteState::default()),
            direct_owner: false,
        })
    }
    pub async fn put(
        &self,
        owner: &str,
        name: &str,
        value: &str,
    ) -> anyhow::Result<SecretMetadata> {
        self.put_if_revision(owner, name, value, None).await
    }
    pub async fn put_if_revision(
        &self,
        owner: &str,
        name: &str,
        value: &str,
        revision: Option<u64>,
    ) -> anyhow::Result<SecretMetadata> {
        firemage_wire::ensure_name(name)?;
        firemage_wire::ensure_secret_value(value)?;
        // New secrets follow the 0.23 name rule; one stored under an older name can be rotated.
        if !firemage_wire::is_alias(name) {
            match firemage_queries::secret(&self.db, owner, name).await {
                Ok(_) => {}
                Err(error) if error.is::<firemage_queries::NotFound>() => {
                    firemage_wire::ensure_alias("secret name", name)?;
                }
                Err(error) => return Err(error),
            }
        }
        let mut nonce = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let aad = format!("firemage-secret-v1\0{owner}\0{name}");
        let ciphertext = self
            .cipher()
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: value.as_bytes(),
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("secret encryption failed"))?;
        let encoded = format!("v1:{}:{}", hex::encode(nonce), hex::encode(ciphertext));
        metadata(
            firemage_queries::put_secret_if_revision(&self.db, owner, name, encoded, revision)
                .await?,
        )
    }
    pub async fn list(&self, owner: &str) -> anyhow::Result<Vec<SecretMetadata>> {
        let rows = firemage_queries::secrets(&self.db, owner).await?;
        let checks = self.remote.checks.lock().await;
        rows.into_iter()
            .map(|row| {
                let saved = checks
                    .get(&(owner.to_owned(), row.name.clone()))
                    .filter(|check| check.0 == row.revision && check.1 == row.incarnation);
                let mut metadata = metadata(row)?;
                if let Some((_, _, check)) = saved {
                    metadata.check = check.clone();
                }
                Ok(metadata)
            })
            .collect()
    }
    pub async fn delete(&self, owner: &str, name: &str) -> anyhow::Result<bool> {
        firemage_wire::ensure_name(name)?;
        firemage_queries::delete_secret(&self.db, owner, name).await
    }
    pub(crate) fn decrypt(&self, row: &firemage_orm::secrets::Model) -> anyhow::Result<String> {
        let owner = &row.owner_id;
        let name = &row.name;
        let fail = || anyhow::anyhow!("secret decryption failed");
        let parts: Vec<_> = row.ciphertext.split(':').collect();
        anyhow::ensure!(
            parts.len() == 3 && parts[0] == "v1",
            "secret decryption failed"
        );
        let nonce = hex::decode(parts[1]).map_err(|_| fail())?;
        anyhow::ensure!(nonce.len() == 24, "secret decryption failed");
        let ciphertext = hex::decode(parts[2]).map_err(|_| fail())?;
        let aad = format!("firemage-secret-v1\0{owner}\0{name}");
        let plain = self
            .cipher()
            .decrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &ciphertext,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| fail())?;
        String::from_utf8(plain).map_err(|_| fail())
    }
    pub(crate) fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&**self.key).into())
    }
    pub fn with_transport(self, transport: Arc<dyn crate::VaultTransport>) -> Self {
        self.with_remote(transport, Vec::new())
    }

    /// The host's DNS grants, matched per request against the owner and proxy rows.
    pub fn with_remote(
        mut self,
        transport: Arc<dyn crate::VaultTransport>,
        dns_delegations: Vec<firemage_wire::OutboundDnsDelegation>,
    ) -> Self {
        self.remote = Arc::new(crate::RemoteState {
            transport: Some(transport),
            dns_delegations,
            ..Default::default()
        });
        self
    }

    /// Enable only while the caller retains the exclusive local engine lock.
    pub fn with_direct_owner(mut self) -> Self {
        self.direct_owner = true;
        self
    }

    pub fn scoped(&self, owner: String) -> ScopedSecrets {
        ScopedSecrets {
            vault: self.clone(),
            owner,
        }
    }
}
#[derive(Clone)]
pub struct ScopedSecrets {
    vault: Vault,
    owner: String,
}
#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for ScopedSecrets {
    fn owned_resolver(&self) -> Option<Arc<dyn firemage_request_signing::SecretResolver>> {
        Some(Arc::new(self.clone()))
    }
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        self.vault.resolve(&self.owner, name).await
    }
    async fn resolve_batch(
        &self,
        names: &[String],
    ) -> anyhow::Result<firemage_request_signing::ResolvedSecrets> {
        self.vault.resolve_batch(&self.owner, names).await
    }
    async fn ensure_current(
        &self,
        stamp: &firemage_request_signing::ResolutionStamp,
    ) -> anyhow::Result<()> {
        self.vault.ensure_current(&self.owner, stamp).await
    }
}

pub(crate) fn metadata(row: firemage_orm::secrets::Model) -> anyhow::Result<SecretMetadata> {
    Ok(SecretMetadata {
        name: row.name,
        updated_at: row.updated_at,
        revision: u64::try_from(row.revision)?,
        check: firemage_wire::SecretCheck {
            status: firemage_wire::SecretCheckStatus::Configured,
            ..Default::default()
        },
        source: row
            .source
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default(),
    })
}
