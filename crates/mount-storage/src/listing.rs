use crate::S3Storage;
use reqwest::{Method, header::HeaderMap};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Listing {
    #[serde(default)]
    contents: Vec<Object>,
    #[serde(default)]
    is_truncated: bool,
    next_continuation_token: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Object {
    pub key: String,
    #[serde(rename = "ETag")]
    pub etag: String,
    pub size: u64,
}

impl S3Storage {
    pub(crate) async fn list(
        &self,
    ) -> anyhow::Result<(Vec<Object>, Vec<firemage_mount_types::RelativePath>)> {
        let mut token = None;
        let mut seen = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut objects = Vec::new();
        let mut retained = BTreeSet::new();
        let prefix = self.grant.root_prefix();
        let mut total = 0u64;
        let mut examined = 0usize;
        loop {
            let mut query = vec![
                ("list-type", "2"),
                ("prefix", prefix.as_str()),
                ("max-keys", "1000"),
            ];
            if let Some(token) = token.as_deref() {
                query.push(("continuation-token", token));
            }
            let response = Self::checked(
                self.send(Method::GET, "", &query, HeaderMap::new(), vec![])
                    .await?,
            )?;
            let xml = Self::bounded(response, 2 * 1024 * 1024).await?;
            let list: Listing = quick_xml::de::from_reader(xml.as_slice())
                .map_err(|_| anyhow::anyhow!("invalid object listing"))?;
            for object in list.contents {
                anyhow::ensure!(
                    object.key.starts_with(&prefix),
                    "object outside mount prefix"
                );
                let name = object.key.strip_prefix(&prefix).unwrap_or_default();
                examined += 1;
                anyhow::ensure!(
                    examined
                        <= self
                            .grant
                            .limits
                            .max_entries
                            .saturating_mul(4)
                            .saturating_add(1024),
                    "object listing exceeds metadata quota"
                );
                if object
                    .key
                    .starts_with(&format!("{}{}/", prefix, crate::grant::PRIVATE))
                {
                    continue;
                }
                let raw = name.trim_end_matches('/').as_bytes();
                let directory = object.key.ends_with('/')
                    && firemage_mount_types::RelativePath::new(raw)
                        .is_ok_and(|path| self.filters.is_traversable(&path));
                if !self.filters.is_selected_bytes(raw) && !directory {
                    let mut bytes = raw;
                    while let Some(at) = bytes.iter().rposition(|b| *b == b'/') {
                        bytes = &bytes[..at];
                        if let Ok(parent) = firemage_mount_types::RelativePath::new(bytes) {
                            retained.insert(parent);
                            anyhow::ensure!(
                                retained.len()
                                    <= self
                                        .grant
                                        .limits
                                        .max_entries
                                        .saturating_mul(4)
                                        .saturating_add(1024),
                                "object parent metadata exceeds quota"
                            );
                        }
                    }
                    continue;
                }
                anyhow::ensure!(
                    object.key.len() <= 1024
                        && object.etag.len() <= 512
                        && keys.insert(object.key.clone()),
                    "invalid object listing entry"
                );
                total = total
                    .checked_add(object.size)
                    .ok_or_else(|| anyhow::anyhow!("object sizes overflow"))?;
                anyhow::ensure!(
                    objects.len() < self.grant.limits.max_entries
                        && total <= self.grant.limits.max_total_bytes
                        && object.size <= self.grant.limits.max_file_bytes,
                    "object mount exceeds quota"
                );
                objects.push(object);
            }
            if !list.is_truncated {
                return Ok((objects, retained.into_iter().collect()));
            }
            let next = list
                .next_continuation_token
                .ok_or_else(|| anyhow::anyhow!("incomplete object listing"))?;
            anyhow::ensure!(
                !next.is_empty()
                    && next.len() <= 4096
                    && seen.insert(next.clone())
                    && seen.len() <= self.grant.limits.max_entries.max(1024),
                "invalid object pagination"
            );
            token = Some(next);
        }
    }
    pub(crate) async fn has_descendants(
        &self,
        path: &firemage_mount_types::RelativePath,
    ) -> anyhow::Result<bool> {
        let prefix = format!("{}/", self.grant.key(path)?);
        let mut token = None::<String>;
        let mut seen = BTreeSet::new();
        loop {
            let mut query = vec![
                ("list-type", "2"),
                ("prefix", prefix.as_str()),
                ("max-keys", "1000"),
            ];
            if let Some(token) = token.as_deref() {
                query.push(("continuation-token", token));
            }
            let response = Self::checked(
                self.send(Method::GET, "", &query, HeaderMap::new(), vec![])
                    .await?,
            )?;
            let list: Listing = quick_xml::de::from_reader(
                Self::bounded(response, 2 * 1024 * 1024).await?.as_slice(),
            )?;
            for object in list.contents {
                anyhow::ensure!(
                    object.key.starts_with(&prefix) && object.key.len() <= 1024,
                    "invalid descendant listing"
                );
                if object.key != prefix {
                    return Ok(true);
                }
            }
            if !list.is_truncated {
                return Ok(false);
            }
            let next = list
                .next_continuation_token
                .ok_or_else(|| anyhow::anyhow!("incomplete descendant listing"))?;
            anyhow::ensure!(
                !next.is_empty()
                    && next.len() <= 4096
                    && seen.insert(next.clone())
                    && seen.len() <= self.grant.limits.max_entries.max(1024),
                "invalid descendant pagination"
            );
            token = Some(next);
        }
    }
}
