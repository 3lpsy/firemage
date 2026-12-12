use crate::Client;
use firemage_wire::{HostUpdateAccepted, HostUpdateCheck, HostUpdateInstall, HostUpdateStatus};
use std::{fmt, time::Duration};

#[derive(Debug, PartialEq, Eq)]
pub enum HostUpdateInstallError {
    InvalidSelection,
    Rejected(u16),
    UnknownOutcome,
}
impl fmt::Display for HostUpdateInstallError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSelection => out.write_str("invalid checked host release identity"),
            Self::Rejected(status) => write!(
                out,
                "host install returned HTTP {status}; inspect update status before retrying"
            ),
            Self::UnknownOutcome => out.write_str(
                "host install outcome is unknown; inspect update status before retrying",
            ),
        }
    }
}
impl std::error::Error for HostUpdateInstallError {}

impl Client {
    pub async fn host_update_status(&self) -> anyhow::Result<HostUpdateStatus> {
        crate::response_json(
            self.authenticated_request("GET", "/v1/host/updates/status")?
                .timeout(Duration::from_secs(45)),
        )
        .await
    }
    pub async fn host_update_check(&self, version: &str) -> anyhow::Result<HostUpdateStatus> {
        firemage_wire::ensure_release_version(version)?;
        crate::response_json(
            self.authenticated_request("POST", "/v1/host/updates/check")?
                .timeout(Duration::from_secs(45))
                .json(&HostUpdateCheck {
                    version: Some(version.into()),
                }),
        )
        .await
    }
    // A dropped response may follow a successful exec; this mutation is sent only once.
    pub async fn host_update_install(
        &self,
        release_id: &str,
    ) -> Result<HostUpdateAccepted, HostUpdateInstallError> {
        if release_id.len() != 64
            || !release_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(HostUpdateInstallError::InvalidSelection);
        }
        let request = self
            .authenticated_request("POST", "/v1/host/updates/install")
            .map_err(|_| HostUpdateInstallError::InvalidSelection)?
            .json(&HostUpdateInstall {
                release_id: release_id.into(),
            });
        let mut response = request
            .send()
            .await
            .map_err(|_| HostUpdateInstallError::UnknownOutcome)?;
        if !response.status().is_success() {
            return Err(HostUpdateInstallError::Rejected(response.status().as_u16()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| HostUpdateInstallError::UnknownOutcome)?
        {
            if chunk.len() > (64usize * 1024).saturating_sub(bytes.len()) {
                return Err(HostUpdateInstallError::UnknownOutcome);
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| HostUpdateInstallError::UnknownOutcome)
    }
    pub async fn ensure_host_health(&self) -> anyhow::Result<()> {
        let response = self
            .authenticated_request("GET", "/health")?
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("host health request failed"))?;
        anyhow::ensure!(
            response.status().as_u16() == 200,
            "host health returned HTTP {}",
            response.status().as_u16()
        );
        Ok(())
    }
}
