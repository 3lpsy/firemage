use crate::S3Storage;
use reqwest::{Method, header::HeaderMap};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;

const PART_BYTES: usize = 8 * 1024 * 1024;
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Upload {
    upload_id: String,
}
impl S3Storage {
    pub(crate) async fn begin_upload(
        &self,
        key: &str,
        headers: HeaderMap,
    ) -> anyhow::Result<String> {
        let reply = Self::checked(
            self.send(Method::POST, key, &[("uploads", "")], headers, vec![])
                .await?,
        )?;
        let xml = Self::bounded(reply, 65536).await?;
        let upload: Upload = quick_xml::de::from_reader(xml.as_slice())
            .map_err(|_| anyhow::anyhow!("invalid multipart response"))?;
        anyhow::ensure!(
            !upload.upload_id.is_empty() && upload.upload_id.len() <= 4096,
            "invalid multipart identity"
        );
        Ok(upload.upload_id)
    }
    pub(crate) async fn abort(&self, key: &str, id: &str) -> anyhow::Result<()> {
        let reply = self
            .send(
                Method::DELETE,
                key,
                &[("uploadId", id)],
                HeaderMap::new(),
                vec![],
            )
            .await?;
        if reply.status().as_u16() != 404 {
            Self::checked(reply)?;
        }
        Ok(())
    }
    pub(crate) async fn upload(
        &self,
        path: &firemage_mount_types::RelativePath,
        size: u64,
        digest: [u8; 32],
        input: &mut dyn Read,
        version: Option<&str>,
        mut headers: HeaderMap,
    ) -> anyhow::Result<()> {
        let key = self.grant.key(path)?;
        if size <= PART_BYTES as u64 {
            let mut body = Vec::new();
            input.take(size + 1).read_to_end(&mut body)?;
            anyhow::ensure!(
                body.len() as u64 == size && Sha256::digest(&body).as_slice() == digest,
                "upload digest mismatch"
            );
            self.write_condition(&mut headers, version, false)?;
            Self::checked(self.send(Method::PUT, &key, &[], headers, body).await?)?;
            return Ok(());
        }
        anyhow::ensure!(
            size.div_ceil(PART_BYTES as u64) <= 10_000,
            "multipart exceeds part limit"
        );
        let mut conditions = HeaderMap::new();
        self.write_condition(&mut conditions, version, true)?;
        let id = self.begin_upload(&key, headers).await?;
        let journal = match self.record_upload(path, &id).await {
            Ok(key) => key,
            Err(error) => {
                self.abort(&key, &id).await?;
                return Err(error);
            }
        };
        let result = self
            .upload_parts(&key, &id, size, digest, input, conditions)
            .await;
        if result.is_err() {
            self.abort(&key, &id)
                .await
                .map_err(|_| anyhow::anyhow!("multipart failed and cleanup requires recovery"))?;
        }
        self.clear_upload(&journal).await?;
        result
    }
    async fn upload_parts(
        &self,
        key: &str,
        id: &str,
        size: u64,
        digest: [u8; 32],
        input: &mut dyn Read,
        conditions: HeaderMap,
    ) -> anyhow::Result<()> {
        let mut hasher = Sha256::new();
        let mut remaining = size;
        let mut complete = String::from("<CompleteMultipartUpload>");
        for part in 1..=size.div_ceil(PART_BYTES as u64) {
            let count = remaining.min(PART_BYTES as u64) as usize;
            let mut bytes = vec![0; count];
            input.read_exact(&mut bytes)?;
            hasher.update(&bytes);
            remaining -= count as u64;
            let part = part.to_string();
            let response = Self::checked(
                self.send(
                    Method::PUT,
                    key,
                    &[("uploadId", id), ("partNumber", &part)],
                    HeaderMap::new(),
                    bytes,
                )
                .await?,
            )?;
            let etag = quick_xml::escape::escape(&Self::etag(&response)?).into_owned();
            complete.push_str(&format!(
                "<Part><PartNumber>{part}</PartNumber><ETag>{etag}</ETag></Part>"
            ));
        }
        let mut tail = [0];
        anyhow::ensure!(
            input.read(&mut tail)? == 0 && hasher.finalize().as_slice() == digest,
            "upload digest mismatch"
        );
        complete.push_str("</CompleteMultipartUpload>");
        let response = Self::checked(
            self.send(
                Method::POST,
                key,
                &[("uploadId", id)],
                conditions,
                complete.into_bytes(),
            )
            .await?,
        )?;
        let body = Self::bounded(response, 65536).await?;
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Completed {
            #[serde(rename = "ETag")]
            etag: String,
        }
        let complete: Completed = quick_xml::de::from_reader(body.as_slice())
            .map_err(|_| anyhow::anyhow!("multipart completion failed"))?;
        anyhow::ensure!(
            !complete.etag.is_empty(),
            "multipart completion has no object version"
        );
        Ok(())
    }
    /// Probe disposable keys, never infer conditional support from a backend name.
    pub async fn verify_capabilities(&mut self) -> anyhow::Result<crate::Capabilities> {
        let key = self
            .grant
            .private_key(&format!("probe-{}", uuid::Uuid::new_v4()));
        let response = Self::checked(
            self.send(Method::PUT, &key, &[], HeaderMap::new(), b"probe".to_vec())
                .await?,
        )?;
        let initial = Self::etag(&response)?;
        let result = self.probe_conditions(&key, &initial).await;
        let cleanup = self
            .send(Method::DELETE, &key, &[], HeaderMap::new(), vec![])
            .await;
        Self::checked(cleanup?)?;
        self.capabilities = result?;
        Ok(self.capabilities)
    }
    async fn probe_conditions(&self, key: &str, etag: &str) -> anyhow::Result<crate::Capabilities> {
        let mut none = HeaderMap::new();
        none.insert("if-none-match", Self::header("*")?);
        let create = self
            .send(Method::PUT, key, &[], none, b"other".to_vec())
            .await?
            .status()
            .as_u16()
            == 412;
        let mut mismatch = HeaderMap::new();
        mismatch.insert("if-match", Self::header("\"firemage-never-matches\"")?);
        let update = self
            .send(Method::PUT, key, &[], mismatch.clone(), b"other".to_vec())
            .await?
            .status()
            .as_u16()
            == 412;
        let put_stable = self.version(key).await?.as_deref() == Some(etag);
        let delete = self
            .send(Method::DELETE, key, &[], mismatch.clone(), vec![])
            .await?
            .status()
            .as_u16()
            == 412;
        let mut absent = HeaderMap::new();
        absent.insert("if-none-match", Self::header("*")?);
        let mut complete = true;
        for condition in [mismatch, absent] {
            Self::checked(
                self.send(Method::PUT, key, &[], HeaderMap::new(), b"probe".to_vec())
                    .await?,
            )?;
            let id = self.begin_upload(key, HeaderMap::new()).await?;
            let outcome = async {
                let part = Self::checked(self.send(Method::PUT, key, &[("uploadId", &id), ("partNumber", "1")], HeaderMap::new(), b"probe".to_vec()).await?)?;
                let etag = quick_xml::escape::escape(&Self::etag(&part)?).into_owned();
                let xml = format!("<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>{etag}</ETag></Part></CompleteMultipartUpload>");
                Ok::<_, anyhow::Error>(self.send(Method::POST, key, &[("uploadId", &id)], condition, xml.into_bytes()).await?.status().as_u16() == 412)
            }.await;
            self.abort(key, &id).await?;
            complete &= outcome?;
        }
        Ok(crate::Capabilities {
            conditional_put: create && update && put_stable,
            conditional_delete: delete,
            conditional_complete: complete,
        })
    }
}
