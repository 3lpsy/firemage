use crate::S3Storage;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_mount_types::{Entry, RelativePath};
use reqwest::{Method, header::HeaderMap};
use sha2::{Digest, Sha256};
pub(crate) const METADATA: &str = "x-amz-meta-firemage-entry";
pub(crate) const REFERENCE: &str = "x-amz-meta-firemage-entry-ref";
impl S3Storage {
    pub(crate) async fn entry_headers(&self, entry: &Entry) -> anyhow::Result<HeaderMap> {
        let bytes = serde_json::to_vec(entry)?;
        anyhow::ensure!(bytes.len() <= 65536, "object metadata exceeds limit");
        let mut headers = HeaderMap::new();
        let encoded = STANDARD.encode(&bytes);
        if encoded.len() <= 1800 {
            headers.insert(METADATA, Self::header(&encoded)?);
        } else {
            let digest = hex::encode(Sha256::digest(&bytes));
            let key = self.grant.private_key(&format!("metadata/{digest}"));
            let mut condition = HeaderMap::new();
            condition.insert("if-none-match", Self::header("*")?);
            let response = self.send(Method::PUT, &key, &[], condition, bytes).await?;
            if response.status().as_u16() != 412 {
                Self::checked(response)?;
                self.metadata_writes
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            headers.insert(REFERENCE, Self::header(&digest)?);
        }
        Ok(headers)
    }
    pub(crate) async fn decode_metadata(
        &self,
        headers: &HeaderMap,
        path: &RelativePath,
    ) -> anyhow::Result<Option<Entry>> {
        let bytes = match (headers.get(METADATA), headers.get(REFERENCE)) {
            (None, None) => return Ok(None),
            (Some(value), None) => {
                anyhow::ensure!(value.len() <= 1800, "object metadata too large");
                STANDARD
                    .decode(value.as_bytes())
                    .map_err(|_| anyhow::anyhow!("invalid object metadata"))?
            }
            (None, Some(value)) => {
                let digest = value
                    .to_str()
                    .map_err(|_| anyhow::anyhow!("invalid metadata reference"))?;
                anyhow::ensure!(
                    digest.len() == 64
                        && digest
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                    "invalid metadata reference"
                );
                let key = self.grant.private_key(&format!("metadata/{digest}"));
                let response = Self::checked(
                    self.send(Method::GET, &key, &[], HeaderMap::new(), vec![])
                        .await?,
                )?;
                let bytes = Self::bounded(response, 65536).await?;
                anyhow::ensure!(
                    hex::encode(Sha256::digest(&bytes)) == digest,
                    "metadata digest mismatch"
                );
                bytes
            }
            _ => anyhow::bail!("ambiguous object metadata"),
        };
        let entry: Entry = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid object metadata"))?;
        entry
            .ensure_valid(path, self.grant.limits.max_file_bytes)
            .map_err(anyhow::Error::msg)?;
        Ok(Some(entry))
    }
}
