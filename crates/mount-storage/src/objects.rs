use crate::S3Storage;
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use reqwest::{Method, header::HeaderMap};
use std::io::{Read, Write};

impl S3Storage {
    pub async fn read(
        &self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> anyhow::Result<()> {
        self.ensure_visible(path)?;
        expected
            .ensure_valid(path, self.grant.limits.max_file_bytes)
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        let EntryKind::File { size, digest } = &expected.kind else {
            return Err(firemage_errors::invalid!(
                "only regular files have readable data"
            ));
        };
        let response = Self::checked(
            self.send(
                Method::GET,
                &self.grant.key(path)?,
                &[],
                HeaderMap::new(),
                vec![],
            )
            .await?,
        )?;
        let (actual_size, actual_digest) = self.hash_response(response, output, *size).await?;
        firemage_errors::ensure_state!(
            actual_size == *size && actual_digest == *digest,
            "object changed during read"
        );
        Ok(())
    }
    pub(crate) async fn version(&self, key: &str) -> anyhow::Result<Option<String>> {
        let response = self
            .send(Method::HEAD, key, &[], HeaderMap::new(), vec![])
            .await?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        Self::etag(&Self::checked(response)?).map(Some)
    }
    pub(crate) fn object_key(
        &self,
        path: &RelativePath,
        entry: Option<&Entry>,
    ) -> anyhow::Result<String> {
        let mut key = self.grant.key(path)?;
        if entry.is_some_and(|e| matches!(e.kind, EntryKind::Directory)) {
            key.push('/');
        }
        Ok(key)
    }
    pub async fn apply(
        &self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> anyhow::Result<()> {
        self.filters.ensure_visible(path, desired)?;
        if let Some(expected) = expected {
            self.filters.ensure_visible(path, expected)?;
        }
        if let Some(leader) = &desired.hardlink {
            self.ensure_visible(leader)?;
        }
        desired
            .ensure_valid(path, self.grant.limits.max_file_bytes)
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        let _guard = self.scan_lock.lock().await;
        let parent = crate::observe::implicit_directory();
        let expected =
            expected.or_else(|| matches!(desired.kind, EntryKind::Directory).then_some(&parent));
        let version = self.precondition(path, expected).await?;
        self.invalidate(path)?;
        firemage_errors::ensure_state!(
            expected.is_none_or(
                |e| std::mem::discriminant(&e.kind) == std::mem::discriminant(&desired.kind)
            ),
            "remove old object kind before replacement"
        );
        let mut headers = self.entry_headers(desired).await?;
        if let EntryKind::File { size, digest } = &desired.kind {
            return self
                .upload(path, *size, *digest, input, version.as_deref(), headers)
                .await;
        }
        let body = match &desired.kind {
            EntryKind::Symlink { target } => target.clone(),
            _ => vec![],
        };
        self.write_condition(&mut headers, version.as_deref(), false)?;
        Self::checked(
            self.send(
                Method::PUT,
                &self.object_key(path, Some(desired))?,
                &[],
                headers,
                body,
            )
            .await?,
        )?;
        Ok(())
    }
    pub async fn remove(&self, path: &RelativePath, expected: &Entry) -> anyhow::Result<()> {
        self.filters.ensure_visible(path, expected)?;
        let _guard = self.scan_lock.lock().await;
        let version = self.precondition(path, Some(expected)).await?;
        self.invalidate(path)?;
        if matches!(expected.kind, EntryKind::Directory) && self.has_descendants(path).await? {
            return Err(firemage_mount_sync::endpoint_error(
                firemage_mount_sync::EndpointErrorKind::DirectoryNotEmpty,
                "object directory is not empty",
            )
            .into());
        }
        if version.is_none() {
            return Ok(());
        }
        firemage_errors::ensure_state!(
            self.capabilities.conditional_delete || self.grant.allow_uncoordinated_writes,
            "backend lacks verified conditional delete support"
        );
        let mut headers = HeaderMap::new();
        if self.capabilities.conditional_delete {
            headers.insert(
                "if-match",
                Self::header(version.as_deref().unwrap_or_default())?,
            );
        }
        Self::checked(
            self.send(
                Method::DELETE,
                &self.object_key(path, Some(expected))?,
                &[],
                headers,
                vec![],
            )
            .await?,
        )?;
        Ok(())
    }
    pub(crate) fn write_condition(
        &self,
        headers: &mut HeaderMap,
        version: Option<&str>,
        multipart: bool,
    ) -> anyhow::Result<()> {
        let supported = if multipart {
            self.capabilities.conditional_complete
        } else {
            self.capabilities.conditional_put
        };
        firemage_errors::ensure_state!(
            supported || self.grant.allow_uncoordinated_writes,
            "backend lacks verified conditional write support"
        );
        if supported {
            headers.insert(
                if version.is_some() {
                    "if-match"
                } else {
                    "if-none-match"
                },
                Self::header(version.unwrap_or("*"))?,
            );
        }
        Ok(())
    }
}
