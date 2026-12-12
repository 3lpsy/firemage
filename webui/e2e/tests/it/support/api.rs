use crate::support::Harness;
use anyhow::Result;
use serde_json::Value;

impl Harness {
    /// Uploads raw bytes with the fixture administrator token, such as a new asset.
    pub async fn api_upload(&self, path: &str, bytes: &[u8]) -> Result<Value> {
        Ok(self
            .client
            .post(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .header("content-type", "application/octet-stream")
            .body(bytes.to_vec())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
    /// PUTs JSON as the fixture administrator, optionally guarded by a quoted `If-Match`.
    pub async fn api_put(&self, path: &str, body: &Value, if_match: Option<&str>) -> Result<Value> {
        let mut request = self
            .client
            .put(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .json(body);
        if let Some(revision) = if_match {
            request = request.header("if-match", format!("\"{revision}\""));
        }
        Ok(request.send().await?.error_for_status()?.json().await?)
    }
}
