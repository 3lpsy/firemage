use crate::backend::Backend;
use firemage_wire::{Snapshot, SnapshotLimits, SnapshotUpload};
use std::path::Path;

impl Backend {
    pub async fn snapshots(&self) -> anyhow::Result<Vec<Snapshot>> {
        match self {
            Self::Remote(client) => client.get("/v1/snapshots").await,
            Self::Direct(direct) => direct.runtime().snapshots(&direct.owner).await,
        }
    }
    pub async fn snapshot(&self, id: &str) -> anyhow::Result<Snapshot> {
        match self {
            Self::Remote(_) => self
                .snapshots()
                .await?
                .into_iter()
                .find(|snapshot| snapshot.id == id)
                .ok_or_else(|| anyhow::anyhow!("snapshot not found")),
            Self::Direct(direct) => direct.runtime().snapshot(&direct.owner, id).await,
        }
    }
    pub async fn upload_snapshot(
        &self,
        input: SnapshotUpload,
        file: &Path,
    ) -> anyhow::Result<Snapshot> {
        match self {
            Self::Remote(client) => {
                let limit = client
                    .get::<SnapshotLimits>("/v1/snapshots/limits")
                    .await?
                    .max_bytes;
                let mut url = reqwest::Url::parse("http://localhost/v1/snapshots")?;
                url.query_pairs_mut()
                    .append_pair("alias", &input.alias)
                    .append_pair("trusted", if input.trusted { "true" } else { "false" });
                let path = format!("{}?{}", url.path(), url.query().unwrap_or_default());
                client.post_file(&path, file, limit).await
            }
            Self::Direct(direct) => {
                let snapshot = direct
                    .runtime()
                    .import_snapshot_file(&direct.owner, input, file)
                    .await?;
                direct.record("snapshot.upload", &snapshot.id).await?;
                Ok(snapshot)
            }
        }
    }
    pub async fn download_snapshot(&self, id: &str, output: &Path) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                // Owners may download but not read the admin-only limits; bound by the listing.
                let limit = match client.get::<SnapshotLimits>("/v1/snapshots/limits").await {
                    Ok(limits) => limits.max_bytes,
                    Err(_) => self.snapshot(id).await?.size_bytes,
                };
                let path = format!("/v1/snapshots/{id}/download");
                let size = client.download_to(&path, output, limit).await?;
                eprintln!("Saved {size} bytes to {}", output.display());
                Ok(())
            }
            Self::Direct(direct) => {
                let (mut file, snapshot) = direct
                    .runtime()
                    .snapshot_download(&direct.owner, id)
                    .await?;
                let mut target = tokio::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(output)
                    .await?;
                tokio::io::copy(&mut file, &mut target).await?;
                eprintln!(
                    "Saved {} bytes to {}",
                    snapshot.size_bytes,
                    output.display()
                );
                Ok(())
            }
        }
    }
    pub async fn trust_snapshot(&self, id: &str) -> anyhow::Result<Snapshot> {
        match self {
            Self::Remote(client) => {
                client
                    .post(
                        &format!("/v1/snapshots/{id}/trust"),
                        &serde_json::Value::Null,
                    )
                    .await
            }
            Self::Direct(direct) => {
                let snapshot = direct.runtime().trust_snapshot(&direct.owner, id).await?;
                direct.record("snapshot.trust", id).await?;
                Ok(snapshot)
            }
        }
    }
    pub async fn delete_snapshot(&self, id: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                client.delete(&format!("/v1/snapshots/{id}")).await?;
            }
            Self::Direct(direct) => {
                direct.runtime().delete_snapshot(&direct.owner, id).await?;
                direct.record("snapshot.delete", id).await?;
            }
        }
        Ok(())
    }
}
