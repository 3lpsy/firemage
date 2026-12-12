use crate::backend::Backend;
use firemage_wire::GuestDirectory;
use tokio::io::AsyncReadExt;

fn run_query(run: Option<&str>) -> String {
    run.map(|run| format!("&run={run}")).unwrap_or_default()
}
impl Backend {
    pub async fn guest_directory(
        &self,
        id: &str,
        inode: u32,
        run: Option<&str>,
    ) -> anyhow::Result<GuestDirectory> {
        match self {
            Self::Remote(client) => {
                client
                    .get(&format!(
                        "/v1/vms/{id}/directory?inode={inode}{}",
                        run_query(run)
                    ))
                    .await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .guest_directory(&direct.owner, id, inode, run)
                    .await
            }
        }
    }
    /// One regular file by inode, type-checked by the runtime and capped at the asset limit.
    pub async fn guest_download(
        &self,
        id: &str,
        inode: u32,
        run: Option<&str>,
    ) -> anyhow::Result<Vec<u8>> {
        match self {
            Self::Remote(client) => {
                let limit = self.asset_max_bytes().await?;
                client
                    .get_bytes(
                        &format!(
                            "/v1/vms/{id}/files/download?inode={inode}{}",
                            run_query(run)
                        ),
                        limit,
                    )
                    .await
            }
            Self::Direct(direct) => {
                let (mut file, size) = direct
                    .runtime()
                    .guest_download(&direct.owner, id, inode, run)
                    .await?;
                let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or_default());
                file.read_to_end(&mut bytes).await?;
                Ok(bytes)
            }
        }
    }
}
