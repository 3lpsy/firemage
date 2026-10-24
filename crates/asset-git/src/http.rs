use crate::{
    failure::{Cause, Failure},
    transport::Operation,
};
use std::{
    io::{self, Cursor, Read, Write},
    sync::Arc,
};

pub(crate) struct Rpc {
    operation: Arc<Operation>,
    url: String,
    advertisement: bool,
    request: Vec<u8>,
    response: Option<Cursor<Vec<u8>>>,
}
impl Rpc {
    pub fn new(operation: Arc<Operation>, url: &str, advertisement: bool) -> Self {
        Self {
            operation,
            url: url.into(),
            advertisement,
            request: vec![],
            response: None,
        }
    }
    async fn execute(&self) -> anyhow::Result<Vec<u8>> {
        let original = reqwest::Url::parse(&self.url)?;
        let mut url = original.clone();
        url.set_path(&format!(
            "{}/{}",
            original.path().trim_end_matches('/'),
            if self.advertisement {
                "info/refs"
            } else {
                "git-upload-pack"
            }
        ));
        if self.advertisement {
            url.query_pairs_mut()
                .append_pair("service", "git-upload-pack");
        }
        let auth = firemage_asset_http::AssetRequestAuth::new(
            &self.url,
            self.operation.context.auth.clone(),
            self.operation.context.secrets.clone(),
        )?;
        for redirects in 0..=5 {
            anyhow::ensure!(
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.fragment().is_none(),
                "invalid Git redirect"
            );
            let mut request = reqwest::Request::new(
                if self.advertisement {
                    reqwest::Method::GET
                } else {
                    reqwest::Method::POST
                },
                url.clone(),
            );
            request.headers_mut().insert(
                reqwest::header::ACCEPT,
                reqwest::header::HeaderValue::from_static(if self.advertisement {
                    "application/x-git-upload-pack-advertisement"
                } else {
                    "application/x-git-upload-pack-result"
                }),
            );
            if !self.advertisement {
                request.headers_mut().insert(
                    reqwest::header::CONTENT_TYPE,
                    reqwest::header::HeaderValue::from_static(
                        "application/x-git-upload-pack-request",
                    ),
                );
                *request.body_mut() = Some(self.request.clone().into());
            }
            auth.apply(&mut request, &self.request).await?;
            let mut response = self.operation.context.client.execute(request).await?;
            if response.status().is_redirection() {
                anyhow::ensure!(redirects < 5, "Git redirect limit exceeded");
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .ok_or_else(|| anyhow::anyhow!("Git redirect missing Location"))?
                    .to_str()?;
                anyhow::ensure!(location.len() <= 4096, "Git redirect too long");
                url = url.join(location)?;
                continue;
            }
            if !response.status().is_success() {
                return Err(self
                    .operation
                    .fail(Failure::HttpStatus(response.status().as_u16())));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                let total = self
                    .operation
                    .transferred
                    .fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::Relaxed)
                    + chunk.len() as u64;
                if total > self.operation.context.maximum_bytes {
                    return Err(self.operation.fail(Failure::TransferLimit));
                }
                bytes.extend_from_slice(&chunk);
            }
            if self.advertisement {
                anyhow::ensure!(
                    bytes.starts_with(b"001e# service=git-upload-pack\n0000"),
                    "invalid Git smart HTTP advertisement"
                );
            }
            return Ok(bytes);
        }
        anyhow::bail!("Git redirect limit exceeded")
    }
}
impl Read for Rpc {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.response.is_none() {
            self.operation.ensure_active().map_err(io::Error::other)?;
            let result = self
                .operation
                .handle
                .block_on(self.execute())
                .map_err(|error| {
                    self.operation.record(Cause::transport(&error, true));
                    io::Error::other("Git HTTPS transfer failed")
                })?;
            if !self.advertisement {
                crate::pack::validate_response(&result, &self.operation).map_err(|error| {
                    self.operation.record(Cause::pack(&error));
                    io::Error::other(error)
                })?;
            }
            self.response = Some(Cursor::new(result));
        }
        self.response.as_mut().expect("response").read(buffer)
    }
}
impl Write for Rpc {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.request.len().saturating_add(bytes.len()) > 16 * 1024 * 1024 {
            return Err(io::Error::other("Git negotiation is too large"));
        }
        self.request.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
