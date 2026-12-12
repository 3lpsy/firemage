use firemage_request_signing::SecretResolver;
use std::{collections::BTreeMap, path::Path, sync::Arc};
pub struct Secrets(pub BTreeMap<String, String>);
#[async_trait::async_trait]
impl SecretResolver for Secrets {
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        Ok(self
            .0
            .get(name)
            .ok_or_else(|| anyhow::anyhow!("missing fixture secret"))?
            .clone()
            .into())
    }
}
pub struct Allowed;
#[async_trait::async_trait]
impl firemage_outbound::ConnectionAuthorizer for Allowed {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        Ok(())
    }
}
pub struct Trust(pub std::sync::Mutex<Option<String>>);
#[async_trait::async_trait]
impl firemage_asset_git::HostTrust for Trust {
    async fn ensure_host_key(&self, _: &str, _: u16, key: &str) -> anyhow::Result<()> {
        let mut saved = self.0.lock().unwrap();
        if let Some(saved) = saved.as_ref() {
            anyhow::ensure!(saved == key, "host key changed");
        } else {
            *saved = Some(key.into());
        }
        Ok(())
    }
}
pub async fn context(
    auth: firemage_wire_assets::AssetSourceAuth,
    secrets: BTreeMap<String, String>,
    ca: Option<String>,
) -> firemage_asset_git::FetchContext {
    let secrets = Secrets(secrets)
        .resolve_batch(&auth.secret_names())
        .await
        .unwrap();
    let client = firemage_outbound::RoutedClient::new(
        firemage_outbound::ClientPolicy {
            timeout: std::time::Duration::from_secs(30),
            ..Default::default()
        },
        firemage_outbound_types::DestinationDns::Server,
        firemage_outbound::PublicResolver::new(&["localhost".into(), "127.0.0.1".into()]),
        Default::default(),
        Arc::new(secrets.clone()),
        Arc::new(Allowed),
        ca,
    )
    .unwrap();
    firemage_asset_git::FetchContext {
        client,
        auth,
        secrets,
        trust: Arc::new(Trust(Default::default())),
        maximum_bytes: 8 * 1024 * 1024,
        maximum_duration: std::time::Duration::from_secs(30),
        scratch_dir: std::env::temp_dir(),
    }
}
pub fn repository(path: &Path) -> git2::Repository {
    git2::Repository::init_opts(
        path,
        git2::RepositoryInitOptions::new()
            .initial_head("main")
            .external_template(false),
    )
    .unwrap()
}
pub fn commit(repo: &git2::Repository, value: &str) -> String {
    std::fs::write(repo.workdir().unwrap().join("script.sh"), value).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        repo.workdir().unwrap().join("script.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("script.sh")).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let signature = git2::Signature::now("Fixture", "fixture@example.test").unwrap();
    let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
    repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        "fixture change",
        &tree,
        &parent.iter().collect::<Vec<_>>(),
    )
    .unwrap()
    .to_string()
}
pub fn files(checkout: &mut firemage_asset_git::GitCheckout) -> BTreeMap<String, Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    checkout
        .file
        .as_file_mut()
        .seek(SeekFrom::Start(0))
        .unwrap();
    tar::Archive::new(checkout.file.as_file_mut())
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}
