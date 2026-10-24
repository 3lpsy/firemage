use crate::S3Storage;
use reqwest::{Method, header::HeaderMap};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PendingUpload {
    pub path: firemage_mount_types::RelativePath,
    pub upload_id: String,
}
impl S3Storage {
    /// A namespace belongs to one durable mount identity, including across server restarts.
    pub async fn ensure_namespace(&self) -> anyhow::Result<()> {
        let key = format!(
            "{}{}/owner",
            self.grant.root_prefix(),
            crate::grant::PRIVATE
        );
        let response = self
            .send(Method::GET, &key, &[], HeaderMap::new(), vec![])
            .await?;
        if response.status().is_success() {
            let owner = Self::bounded(response, 128).await?;
            anyhow::ensure!(
                owner == self.grant.mount_id.as_bytes(),
                "object prefix belongs to another mount coordinator"
            );
            return Ok(());
        }
        anyhow::ensure!(
            response.status().as_u16() == 404,
            "object namespace ownership lookup failed"
        );
        let prefix = format!("{}{}/", self.grant.root_prefix(), crate::grant::PRIVATE);
        let response = Self::checked(
            self.send(
                Method::GET,
                "",
                &[("list-type", "2"), ("prefix", &prefix), ("max-keys", "1")],
                HeaderMap::new(),
                vec![],
            )
            .await?,
        )?;
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Existing {
            #[serde(default)]
            contents: Vec<Exists>,
        }
        #[derive(Deserialize)]
        struct Exists {}
        let body = Self::bounded(response, 65536).await?;
        let existing: Existing = quick_xml::de::from_reader(body.as_slice())
            .map_err(|_| anyhow::anyhow!("invalid namespace listing"))?;
        anyhow::ensure!(
            existing.contents.is_empty(),
            "reserved object namespace already contains data"
        );
        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", Self::header("*")?);
        let response = self
            .send(
                Method::PUT,
                &key,
                &[],
                headers,
                self.grant.mount_id.as_bytes().to_vec(),
            )
            .await?;
        if response.status().as_u16() == 412 {
            let response = Self::checked(
                self.send(Method::GET, &key, &[], HeaderMap::new(), vec![])
                    .await?,
            )?;
            anyhow::ensure!(
                Self::bounded(response, 128).await? == self.grant.mount_id.as_bytes(),
                "object namespace was claimed by another coordinator"
            );
        } else {
            Self::checked(response)?;
        }
        Ok(())
    }
    pub(crate) async fn record_upload(
        &self,
        path: &firemage_mount_types::RelativePath,
        id: &str,
    ) -> anyhow::Result<String> {
        let record = PendingUpload {
            path: path.clone(),
            upload_id: id.into(),
        };
        let key = self
            .grant
            .private_key(&format!("uploads/{}", uuid::Uuid::new_v4()));
        Self::checked(
            self.send(
                Method::PUT,
                &key,
                &[],
                HeaderMap::new(),
                serde_json::to_vec(&record)?,
            )
            .await?,
        )?;
        Ok(key)
    }
    pub(crate) async fn clear_upload(&self, key: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            key.starts_with(&self.grant.private_key("uploads/")),
            "invalid upload journal key"
        );
        Self::checked(
            self.send(Method::DELETE, key, &[], HeaderMap::new(), vec![])
                .await?,
        )?;
        Ok(())
    }
    /// Abort only IDs in this mount's private journal; never sweep unrelated multipart work.
    pub async fn recover_uploads(&self) -> anyhow::Result<()> {
        let prefix = self.grant.private_key("uploads/");
        let mut token = String::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut count = 0usize;
        loop {
            let mut query = vec![
                ("list-type", "2"),
                ("prefix", prefix.as_str()),
                ("max-keys", "1000"),
            ];
            if !token.is_empty() {
                query.push(("continuation-token", &token));
            }
            let response = Self::checked(
                self.send(Method::GET, "", &query, HeaderMap::new(), vec![])
                    .await?,
            )?;
            #[derive(Deserialize)]
            #[serde(rename_all = "PascalCase")]
            struct Listing {
                #[serde(default)]
                contents: Vec<Record>,
                #[serde(default)]
                is_truncated: bool,
                next_continuation_token: Option<String>,
            }
            #[derive(Deserialize)]
            #[serde(rename_all = "PascalCase")]
            struct Record {
                key: String,
            }
            let body = Self::bounded(response, 2 * 1024 * 1024).await?;
            let list: Listing = quick_xml::de::from_reader(body.as_slice())
                .map_err(|_| anyhow::anyhow!("invalid upload recovery listing"))?;
            for record in list.contents {
                count += 1;
                anyhow::ensure!(
                    count <= self.grant.limits.max_entries && record.key.starts_with(&prefix),
                    "invalid recovery journal listing"
                );
                let name = record.key.strip_prefix(&prefix).unwrap_or_default();
                anyhow::ensure!(
                    uuid::Uuid::parse_str(name).is_ok(),
                    "invalid upload recovery record"
                );
                let response = Self::checked(
                    self.send(Method::GET, &record.key, &[], HeaderMap::new(), vec![])
                        .await?,
                )?;
                let pending: PendingUpload =
                    serde_json::from_slice(&Self::bounded(response, 16384).await?)?;
                anyhow::ensure!(
                    !pending.upload_id.is_empty() && pending.upload_id.len() <= 4096,
                    "invalid upload recovery identity"
                );
                let key = self.grant.key(&pending.path)?;
                self.abort(&key, &pending.upload_id).await?;
                self.clear_upload(&record.key).await?;
            }
            if !list.is_truncated {
                self.collect_metadata().await?;
                return Ok(());
            }
            token = list
                .next_continuation_token
                .ok_or_else(|| anyhow::anyhow!("incomplete recovery journal listing"))?;
            anyhow::ensure!(
                !token.is_empty() && token.len() <= 4096 && seen.insert(token.clone()),
                "invalid recovery pagination"
            );
        }
    }
}
