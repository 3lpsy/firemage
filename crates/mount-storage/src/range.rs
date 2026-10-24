use crate::S3Storage;
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use reqwest::{Method, header::HeaderMap};
impl S3Storage {
    /// Read a bounded range guarded by the content version validated against the baseline.
    pub async fn read_range(
        &self,
        path: &RelativePath,
        expected: &Entry,
        offset: u64,
        length: u64,
        output: &mut dyn std::io::Write,
    ) -> anyhow::Result<()> {
        self.ensure_visible(path)?;
        let EntryKind::File { size, .. } = expected.kind else {
            anyhow::bail!("only files support ranged reads")
        };
        let end = offset
            .checked_add(length)
            .ok_or_else(|| anyhow::anyhow!("invalid object range"))?;
        anyhow::ensure!(
            length > 0 && length <= 8 * 1024 * 1024 && end <= size,
            "invalid object range"
        );
        let version = self
            .precondition(path, Some(expected))
            .await?
            .ok_or_else(|| anyhow::anyhow!("object disappeared"))?;
        let mut headers = HeaderMap::new();
        headers.insert("if-match", Self::header(&version)?);
        headers.insert(
            "range",
            Self::header(&format!("bytes={offset}-{}", end - 1))?,
        );
        let response = self
            .send(Method::GET, &self.grant.key(path)?, &[], headers, vec![])
            .await?;
        anyhow::ensure!(
            response.status().as_u16() == 206
                && response.headers().get("content-range").is_some_and(
                    |value| value == format!("bytes {offset}-{}/{size}", end - 1).as_str()
                ),
            "invalid object range response"
        );
        let (read, _) = self.hash_response(response, output, length).await?;
        anyhow::ensure!(read == length, "incomplete object range");
        Ok(())
    }
}
