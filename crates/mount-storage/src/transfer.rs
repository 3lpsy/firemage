use crate::S3Storage;
use sha2::{Digest, Sha256};
use std::io::Write;

impl S3Storage {
    pub(crate) async fn hash_response(
        &self,
        mut response: reqwest::Response,
        output: &mut dyn Write,
        maximum: u64,
    ) -> anyhow::Result<(u64, [u8; 32])> {
        let mut size = 0u64;
        let mut digest = Sha256::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("object read failed"))?
        {
            size = size
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| anyhow::anyhow!("object size overflow"))?;
            anyhow::ensure!(size <= maximum, "object exceeds size limit");
            for block in chunk.chunks(65536) {
                self.ensure_authorized().await?;
                tokio::time::sleep(self.transfer_rate.reserve(block.len())?).await;
                self.ensure_authorized().await?;
                digest.update(block);
                output.write_all(block)?;
            }
        }
        Ok((size, digest.finalize().into()))
    }
}
