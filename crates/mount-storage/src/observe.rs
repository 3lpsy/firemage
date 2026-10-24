use crate::{S3Storage, cache::Content};
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use reqwest::{Method, header::HeaderMap};
use sha2::{Digest, Sha256};

impl S3Storage {
    pub(crate) fn ensure_visible(&self, path: &RelativePath) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.filters.is_selected(path),
            "path is excluded from this mount"
        );
        Ok(())
    }
    // ETags identify cached bytes, never replace our content digest or metadata validation.
    pub(crate) async fn observe_object(
        &self,
        key: &str,
        path: &RelativePath,
    ) -> anyhow::Result<Option<(Entry, String)>> {
        anyhow::ensure!(
            self.filters.is_selected(path) || self.filters.is_traversable(path),
            "path is excluded from this mount"
        );
        let response = self
            .send(Method::HEAD, key, &[], HeaderMap::new(), vec![])
            .await?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        let response = Self::checked(response)?;
        anyhow::ensure!(
            key.ends_with('/') || self.filters.is_selected(path),
            "unselected object occupies an included parent directory"
        );
        let etag = Self::etag(&response)?;
        let size: u64 = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("object size is missing"))?;
        anyhow::ensure!(
            size <= self.grant.limits.max_file_bytes,
            "object exceeds file limit"
        );
        let metadata = self.decode_metadata(response.headers(), path).await?;
        let digest = match self.cached_content(key, &etag, size)? {
            Some(digest) => digest,
            None => {
                let mut headers = HeaderMap::new();
                headers.insert("if-match", Self::header(&etag)?);
                let response =
                    Self::checked(self.send(Method::GET, key, &[], headers, vec![]).await?)?;
                anyhow::ensure!(
                    Self::etag(&response)? == etag,
                    "object changed during observation"
                );
                let (read, digest) = self
                    .hash_response(response, &mut std::io::sink(), size)
                    .await?;
                anyhow::ensure!(read == size, "object size changed during observation");
                self.cache_content(
                    key,
                    Content {
                        etag: etag.clone(),
                        size,
                        digest,
                    },
                )?;
                digest
            }
        };
        anyhow::ensure!(
            !key.ends_with('/') || size == 0,
            "nonempty directory marker is unsupported"
        );
        let ordinary = Entry {
            kind: EntryKind::File { size, digest },
            mode: 0o644,
            hardlink: None,
            xattrs: Default::default(),
            modified_ns: None,
        };
        let entry = match metadata {
            Some(entry) => {
                let valid = match &entry.kind {
                    EntryKind::File {
                        size: expected,
                        digest: hash,
                    } => *expected == size && *hash == digest,
                    EntryKind::Directory => size == 0 && key.ends_with('/'),
                    EntryKind::Symlink { target } => {
                        Sha256::digest(target).as_slice() == digest && size == target.len() as u64
                    }
                };
                if valid { entry } else { ordinary }
            }
            None if key.ends_with('/') => implicit_directory(),
            None => ordinary,
        };
        self.filters.ensure_visible(path, &entry)?;
        Ok(Some((entry, etag)))
    }
}
pub(crate) fn implicit_directory() -> Entry {
    Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        hardlink: None,
        xattrs: Default::default(),
        modified_ns: None,
    }
}
