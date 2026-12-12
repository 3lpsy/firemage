use crate::CredentialRuntime;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_identity_import::{ImportRequest, ImportResponse, Importer};
use firemage_wire::*;
use zeroize::Zeroizing;

pub(super) struct Prepared {
    pub result: ImportResponse,
    pub private: Zeroizing<Vec<u8>>,
    pub source_certificate: Option<PublicMaterial>,
    pub generic_references: Vec<String>,
}

impl CredentialRuntime {
    pub(super) async fn prepare_identity(
        &self,
        owner: &str,
        input: &mut IdentityImport,
        replace_certificate: bool,
    ) -> anyhow::Result<Prepared> {
        input.validate()?;
        firemage_queries::user(self.db(), owner).await?;
        let mut generic_references = Vec::new();
        let mut request = ImportRequest {
            replace_certificate,
            purpose: input.purpose,
            unlock_mode: input.unlock_mode,
            private_key_base64: None,
            passphrase: input.passphrase.take().unwrap_or_default(),
            certificate_base64: input.certificate_base64.take(),
            generate: None,
            csr_subject: None,
        };
        match &mut input.source {
            IdentityImportSource::Upload { private_key_base64 } => {
                request.private_key_base64 = Some(std::mem::take(private_key_base64));
            }
            IdentityImportSource::Secret { name } => {
                ensure_name(name)?;
                let secret = Zeroizing::new(
                    self.host
                        .secrets()
                        .await?
                        .resolve(owner, name)
                        .await?
                        .into_inner(),
                );
                request.private_key_base64 = Some(STANDARD.encode(secret.as_bytes()).into());
                generic_references =
                    firemage_queries::secret_referrers(self.db(), owner, name).await?;
                generic_references
                    .push(format!("source secret {name} remains in the general vault"));
            }
            IdentityImportSource::Generate {
                algorithm,
                csr_subject,
            } => {
                request.generate = Some(*algorithm);
                request.csr_subject = csr_subject.take();
            }
        }
        let source_certificate = if let Some(id) = input.certificate_asset_id.as_deref() {
            let _assets = self.lock("file-assets").await;
            let row = firemage_queries::file_asset(self.db(), owner, id).await?;
            firemage_errors::ensure_valid!(
                row.size_bytes >= 0 && row.size_bytes as usize <= MAX_IMPORT_BYTES,
                "certificate asset exceeds 1 MiB"
            );
            let bytes = self
                .assets()
                .file_asset_bytes_locked(owner, id, MAX_IMPORT_BYTES as u64)
                .await?;
            request.certificate_base64 = Some(STANDARD.encode(bytes));
            Some(PublicMaterial {
                asset_id: row.id,
                sha256: row.sha256,
                role: "source-certificate".into(),
            })
        } else {
            None
        };
        let original = if input.unlock_mode == UnlockMode::Manual {
            Some(Zeroizing::new(
                STANDARD
                    .decode(
                        request
                            .private_key_base64
                            .as_ref()
                            .ok_or_else(|| {
                                firemage_errors::invalid!("manual unlock requires an encrypted key")
                            })?
                            .expose(),
                    )
                    .map_err(|_| firemage_errors::invalid!("invalid key encoding"))?,
            ))
        } else {
            None
        };
        let (uid, gid) = self.credential_worker_identity()?;
        let result = Importer::new(uid, gid)?.import(&request).await?;
        let private = match original {
            Some(bytes) => bytes,
            None => Zeroizing::new(
                STANDARD
                    .decode(result.canonical_key_base64.expose())
                    .map_err(|_| anyhow::anyhow!("invalid canonical credential encoding"))?,
            ),
        };
        Ok(Prepared {
            result,
            private,
            source_certificate,
            generic_references,
        })
    }

    pub async fn validate_managed_identity(
        &self,
        owner: &str,
        mut input: IdentityImport,
    ) -> anyhow::Result<IdentityImportPreview> {
        let mut prepared = self.prepare_identity(owner, &mut input, false).await?;
        Ok(IdentityImportPreview {
            algorithm: std::mem::take(&mut prepared.result.algorithm),
            fingerprint: std::mem::take(&mut prepared.result.fingerprint),
            certificate: prepared.result.certificate.take(),
            encrypted: prepared.result.encrypted,
            warnings: if input.unlock_mode == UnlockMode::Manual {
                vec!["This key must be unlocked separately for each VM run.".into()]
            } else {
                Vec::new()
            },
            remaining_generic_references: prepared.generic_references,
            public_csr: prepared.result.public_csr.take(),
        })
    }
}
