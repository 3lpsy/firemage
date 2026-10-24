use crate::{Client, response_json};
use anyhow::Context;
use serde::de::DeserializeOwned;
use std::path::Path;
use tokio::io::AsyncWriteExt;

impl Client {
    pub async fn put_bytes<T: DeserializeOwned>(
        &self,
        path: &str,
        bytes: Vec<u8>,
    ) -> anyhow::Result<T> {
        self.request_body("PUT", path, bytes.into(), None).await
    }
    pub async fn post_bytes<T: DeserializeOwned>(
        &self,
        path: &str,
        bytes: Vec<u8>,
    ) -> anyhow::Result<T> {
        self.request_body("POST", path, bytes.into(), None).await
    }
    /// POSTs a regular file of 1 to `maximum` bytes, streamed from disk.
    pub async fn post_file<T: DeserializeOwned>(
        &self,
        path: &str,
        file: &Path,
        maximum: u64,
    ) -> anyhow::Result<T> {
        let source = tokio::fs::File::open(file)
            .await
            .with_context(|| format!("opening {}", file.display()))?;
        let metadata = source.metadata().await?;
        anyhow::ensure!(metadata.is_file(), "upload must be a regular file");
        let size = metadata.len();
        anyhow::ensure!(
            size > 0 && size <= maximum,
            "upload must contain 1-{maximum} bytes"
        );
        let stream = tokio_util::io::ReaderStream::new(tokio::io::AsyncReadExt::take(source, size));
        let body = reqwest::Body::wrap_stream(stream);
        self.request_body("POST", path, body, Some(size)).await
    }
    pub async fn get_bytes(&self, path: &str, maximum: u64) -> anyhow::Result<Vec<u8>> {
        let mut response = self.download(path, maximum).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure_within(bytes.len() as u64 + chunk.len() as u64, maximum)?;
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    /// Streams a download of at most `maximum` bytes into a new private file at `output`;
    /// a failed transfer removes the partial file.
    pub async fn download_to(
        &self,
        path: &str,
        output: &Path,
        maximum: u64,
    ) -> anyhow::Result<u64> {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(output)
            .await
            .with_context(|| format!("creating {}", output.display()))?;
        let result = async {
            let mut response = self.download(path, maximum).await?;
            let mut written = 0u64;
            while let Some(chunk) = response.chunk().await? {
                written += chunk.len() as u64;
                ensure_within(written, maximum)?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
            anyhow::Ok(written)
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(output).await;
        }
        result
    }
    // Sends the GET and checks the status and declared length; callers bound the stream.
    async fn download(&self, path: &str, maximum: u64) -> anyhow::Result<reqwest::Response> {
        let response = self
            .authenticated_request("GET", path)?
            .send()
            .await
            .context("connecting to Firemage")?;
        let status = response.status();
        anyhow::ensure!(status.is_success(), "Firemage HTTP {status}");
        anyhow::ensure!(
            response.content_length().is_none_or(|size| size <= maximum),
            "Firemage download exceeds {maximum} bytes"
        );
        Ok(response)
    }
    async fn request_body<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: reqwest::Body,
        length: Option<u64>,
    ) -> anyhow::Result<T> {
        let mut request = self
            .authenticated_request(method, path)?
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream");
        if let Some(length) = length {
            request = request.header(reqwest::header::CONTENT_LENGTH, length);
        }
        response_json(request.body(body)).await
    }
}

fn ensure_within(received: u64, maximum: u64) -> anyhow::Result<()> {
    anyhow::ensure!(
        received <= maximum,
        "Firemage download exceeds {maximum} bytes"
    );
    Ok(())
}
