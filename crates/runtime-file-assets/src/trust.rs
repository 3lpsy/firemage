use crate::FileAssetsHost;
use firemage_wire::GitHostKeyPolicy;
use std::sync::{Arc, Mutex};

pub struct Trust {
    pub host: Arc<dyn FileAssetsHost>,
    pub owner: String,
    pub asset: String,
    pub policy: GitHostKeyPolicy,
    pub reset: bool,
    pub pending: Mutex<Vec<firemage_orm::asset_host_keys::Model>>,
    pub client: firemage_outbound::RoutedClient,
}
#[async_trait::async_trait]
impl firemage_asset_git::HostTrust for Trust {
    async fn ensure_host_key(&self, host: &str, port: u16, key: &str) -> anyhow::Result<()> {
        self.client.ensure_authorized().await?;
        let host = host.to_ascii_lowercase();
        let parsed = ssh_key::PublicKey::from_openssh(key)?;
        match &self.policy {
            GitHostKeyPolicy::Ignore => {}
            GitHostKeyPolicy::KnownHosts { known_hosts } => {
                let validated = firemage_identity_trust::validate_trust(
                    &firemage_wire::TrustConfiguration::Ssh {
                        host: host.clone(),
                        port,
                        mode: firemage_wire::SshTrustMode::Preapproved,
                        upstream_proxy_id: None,
                        connection: None,
                    },
                    known_hosts.as_bytes(),
                )?;
                if !(validated.ssh_keys.iter().any(|trusted| {
                    !trusted.is_ca && trusted.key == parsed.to_bytes().unwrap_or_default()
                })) {
                    return Err(firemage_errors::upstream!(
                        "Git SSH host key does not match known hosts"
                    ));
                };
            }
            GitHostKeyPolicy::Tofu if !self.reset => {
                firemage_queries::ensure_asset_host_key(
                    self.host.db(),
                    &self.owner,
                    &self.asset,
                    &host,
                    port,
                    key,
                )
                .await?;
            }
            GitHostKeyPolicy::Tofu => {
                let mut keys = self
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(old) = keys
                    .iter()
                    .find(|old| old.host == host && old.port == i32::from(port))
                {
                    if !(old.public_key == key) {
                        return Err(firemage_errors::upstream!(
                            "Git SSH host key changed during fetch"
                        ));
                    };
                } else {
                    keys.push(firemage_orm::asset_host_keys::Model {
                        owner_id: self.owner.clone(),
                        asset_id: self.asset.clone(),
                        host,
                        port: i32::from(port),
                        public_key: key.into(),
                    });
                }
            }
        }
        Ok(())
    }
}
