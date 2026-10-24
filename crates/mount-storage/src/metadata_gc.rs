use crate::{
    S3Storage,
    entry_metadata::{METADATA, REFERENCE},
};
use reqwest::{Method, header::HeaderMap};
use serde::Deserialize;
use std::{collections::BTreeSet, sync::atomic::Ordering};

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
struct Object {
    key: String,
}

impl S3Storage {
    /// The private metadata namespace belongs exclusively to this coordinator.
    pub async fn collect_metadata(&self) -> anyhow::Result<usize> {
        let _guard = self.scan_lock.lock().await;
        self.collect_metadata_locked().await
    }
    pub(crate) async fn collect_metadata_locked(&self) -> anyhow::Result<usize> {
        let metadata = self.grant.private_key("metadata/");
        let keys = self.metadata_gc_keys(&metadata).await?;
        let private = format!("{}{}/", self.grant.root_prefix(), crate::grant::PRIVATE);
        let mut references = BTreeSet::new();
        let candidates: Vec<_> = keys
            .iter()
            .filter_map(|key| {
                key.strip_prefix(&metadata)
                    .filter(|suffix| is_digest(suffix))
                    .map(|suffix| (key.clone(), suffix.to_owned()))
            })
            .collect();
        if candidates.is_empty() {
            self.metadata_writes.store(0, Ordering::Relaxed);
            return Ok(0);
        }
        let keys = self.metadata_gc_keys(&self.grant.root_prefix()).await?;
        let uploads = self.grant.private_key("uploads/");
        if keys.iter().any(|key| key.starts_with(&uploads)) {
            return Ok(0);
        }
        // Ignored files still own metadata references. Audit headers without fetching their bodies.
        for key in keys.iter().filter(|key| !key.starts_with(&private)) {
            if key.split('/').any(|part| matches!(part, "." | "..")) {
                return Ok(0);
            }
            let response = Self::checked(
                self.send(Method::HEAD, key, &[], HeaderMap::new(), vec![])
                    .await?,
            )?;
            if let Some(value) = response.headers().get(REFERENCE) {
                anyhow::ensure!(
                    !response.headers().contains_key(METADATA),
                    "ambiguous object metadata during collection"
                );
                let digest = value.to_str()?;
                anyhow::ensure!(
                    is_digest(digest),
                    "invalid object metadata reference during collection"
                );
                references.insert(digest.to_owned());
            }
        }
        let mut removed = 0;
        for (key, digest) in candidates {
            if !references.contains(&digest) {
                Self::checked(
                    self.send(Method::DELETE, &key, &[], HeaderMap::new(), vec![])
                        .await?,
                )?;
                removed += 1;
            }
        }
        self.metadata_writes.store(0, Ordering::Relaxed);
        Ok(removed)
    }

    async fn metadata_gc_keys(&self, prefix: &str) -> anyhow::Result<BTreeSet<String>> {
        let mut token = None::<String>;
        let mut seen = BTreeSet::new();
        let mut keys = BTreeSet::new();
        loop {
            let mut query = vec![("list-type", "2"), ("prefix", prefix), ("max-keys", "1000")];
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
                    object.key.starts_with(prefix)
                        && object.key.len() <= 1024
                        && keys.insert(object.key),
                    "invalid metadata collection listing"
                );
                anyhow::ensure!(
                    keys.len()
                        <= self
                            .grant
                            .limits
                            .max_entries
                            .saturating_mul(8)
                            .saturating_add(65536),
                    "metadata collection listing exceeds quota"
                );
            }
            if !list.is_truncated {
                return Ok(keys);
            }
            let next = list
                .next_continuation_token
                .ok_or_else(|| anyhow::anyhow!("incomplete metadata collection listing"))?;
            anyhow::ensure!(
                !next.is_empty()
                    && next.len() <= 4096
                    && seen.insert(next.clone())
                    && seen.len() <= self.grant.limits.max_entries.max(1024),
                "invalid metadata collection pagination"
            );
            token = Some(next);
        }
    }
}
fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
