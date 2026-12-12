#![allow(unsafe_code)]
use std::{
    collections::BTreeMap,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

pub struct ProxySecrets(BTreeMap<String, String>);
#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for ProxySecrets {
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        self.0
            .get(name)
            .cloned()
            .map(firemage_request_signing::Secret::new)
            .ok_or_else(|| anyhow::anyhow!("client upstream secret is unavailable"))
    }
}

pub async fn client(
    config: &firemage_config::Client,
    token: Option<String>,
) -> anyhow::Result<firemage_client::Client> {
    let secrets = load_secrets(config.upstream_secrets.as_deref())?;
    let policy = firemage_outbound::ClientPolicy {
        proxy: config.upstream.clone(),
        require_proxy: config.upstream.is_some(),
        timeout: std::time::Duration::from_secs(900),
        ..Default::default()
    };
    firemage_client::Client::with_policy(
        config
            .url
            .as_deref()
            .unwrap_or(firemage_config::DEFAULT_URL),
        config.client_socket.as_deref(),
        token,
        config.ca_cert.as_deref(),
        &policy,
        &secrets,
    )
    .await
}

pub fn load_secrets(path: Option<&std::path::Path>) -> anyhow::Result<ProxySecrets> {
    let mut secrets = BTreeMap::new();
    if let Some(path) = path {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let metadata = file.metadata()?;
        anyhow::ensure!(
            metadata.is_file()
                && metadata.len() <= 65536
                && metadata.mode() & 0o077 == 0
                && metadata.uid() == unsafe { libc::geteuid() },
            "client proxy secrets file must be private, owned by this user and at most 64 KiB"
        );
        let mut bytes = Vec::new();
        file.take(65537).read_to_end(&mut bytes)?;
        anyhow::ensure!(
            bytes.len() <= 65536,
            "client proxy secrets file exceeds 64 KiB"
        );
        secrets = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid client proxy secrets file"))?;
    }
    Ok(ProxySecrets(secrets))
}
