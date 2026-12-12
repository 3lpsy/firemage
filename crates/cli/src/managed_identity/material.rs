use super::args::Material;
use base64::Engine;
use firemage_cli_support::{backend, resolve};
use firemage_wire::{IdentityImport, IdentityImportSource, UnlockMode};
use std::{io::Read, path::Path};
use zeroize::Zeroizing;

pub fn read(path: &Path) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::new());
    let limit = firemage_wire::MAX_IMPORT_BYTES as u64 + 1;
    if path == Path::new("-") {
        std::io::stdin()
            .lock()
            .take(limit)
            .read_to_end(&mut bytes)?;
    } else {
        std::fs::File::open(path)?
            .take(limit)
            .read_to_end(&mut bytes)?;
    }
    anyhow::ensure!(
        !bytes.is_empty() && bytes.len() <= firemage_wire::MAX_IMPORT_BYTES,
        "credential material must contain 1 to 1048576 bytes"
    );
    Ok(bytes)
}

pub fn encoded(path: &Path) -> anyhow::Result<String> {
    Ok(base64::engine::general_purpose::STANDARD.encode(&*read(path)?))
}

pub fn passphrase(prompt: bool) -> anyhow::Result<Option<firemage_redact::Secret<String>>> {
    prompt.then(prompt_passphrase).transpose()
}

pub fn prompt_passphrase() -> anyhow::Result<firemage_redact::Secret<String>> {
    Ok(rpassword::prompt_password("Key passphrase: ")?.into())
}

impl Material {
    pub async fn input(mut self, backend: &backend::Backend) -> anyhow::Result<IdentityImport> {
        if let Some(reference) = self.certificate_asset.take() {
            self.certificate_asset = Some(resolve::asset(backend, &reference).await?);
        }
        anyhow::ensure!(
            self.certificate.as_deref() != Some(Path::new("-"))
                || self.file.as_deref() != Some(Path::new("-")),
            "only one input can read stdin"
        );
        let source = match (self.file, self.secret, self.generate) {
            (Some(path), None, None) => IdentityImportSource::Upload {
                private_key_base64: encoded(&path)?.into(),
            },
            (None, Some(name), None) => IdentityImportSource::Secret { name },
            (None, None, Some(algorithm)) => IdentityImportSource::Generate {
                algorithm: serde_json::from_value(algorithm.into())?,
                csr_subject: self.common_name,
            },
            _ => anyhow::bail!("select a file, existing secret or generated key"),
        };
        let input = IdentityImport {
            alias: self.alias,
            description: self.description,
            purpose: serde_json::from_value(self.purpose.into())?,
            unlock_mode: if self.manual_unlock {
                UnlockMode::Manual
            } else {
                UnlockMode::Managed
            },
            source,
            passphrase: passphrase(self.passphrase)?,
            certificate_base64: self.certificate.as_deref().map(encoded).transpose()?,
            certificate_asset_id: self.certificate_asset,
        };
        input.validate()?;
        Ok(input)
    }
}
