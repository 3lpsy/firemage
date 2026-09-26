use crate::Runtime;
use firemage_wire::{BootFile, EnvironmentValue, FileEncoding, SeedEntry, VmSpec};

impl Runtime {
    pub(crate) async fn seed_files(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Vec<BootFile>> {
        let mut files = spec.files.clone();
        if spec.web_terminal.is_some() {
            files.push(self.guest_binary_file().await?);
        }
        files.extend(self.attachment_files(owner, spec).await?);
        files.extend(self.secret_attachment_files(owner, spec).await?);
        if spec.is_managed_oci() {
            files.push(file(
                "firemage/workload.sh",
                crate::workload::script(
                    spec.kind(),
                    spec.workload.as_ref().and_then(|w| w.command.as_deref()),
                ),
            ));
        }
        let mut values = std::collections::BTreeMap::new();
        for (name, value) in &spec.environment {
            values.insert(
                name.clone(),
                match value {
                    EnvironmentValue::Plain(value) => value.clone(),
                    EnvironmentValue::Secret { secret } => {
                        self.secrets().await?.resolve(owner, secret).await?
                    }
                },
            );
        }
        if let Some(net) = &spec.network {
            let row = firemage_queries::network(&self.db, owner, &net.network).await?;
            let network: firemage_wire::NetworkSpec = serde_json::from_str(&row.spec)?;
            files.push(file("firemage/network.sh", format!("ip link set eth0 up\nip addr flush dev eth0\nip addr add {}/{} dev eth0\nip route replace default via {} dev eth0\n", net.address, network.subnet.prefix_len(), network.gateway)));
            if matches!(network.policy, firemage_wire::NetworkPolicy::FiremageOnly) {
                let port = spec
                    .egress
                    .as_ref()
                    .and_then(|e| e.http.as_ref())
                    .map(|http| http.port)
                    .unwrap_or(spec.egress_http_port);
                let proxy = format!("http://{}:{}", network.gateway, port);
                for name in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY"] {
                    values.insert(name.into(), proxy.clone());
                }
                for name in ["no_proxy", "NO_PROXY"] {
                    values.insert(name.into(), String::new());
                }
                for name in [
                    "SSL_CERT_FILE",
                    "REQUESTS_CA_BUNDLE",
                    "NODE_EXTRA_CA_CERTS",
                    "CURL_CA_BUNDLE",
                ] {
                    values.insert(name.into(), "/firemage/input/firemage/ca.pem".into());
                }
                files.push(file(
                    "firemage/ca.pem",
                    self.egress().await?.ca_certificate_pem(),
                ));
            }
        }
        if !values.is_empty() {
            let script = values
                .into_iter()
                .map(|(name, value)| {
                    format!("export {name}='{}'\n", value.replace('\'', "'\"'\"'"))
                })
                .collect::<String>();
            files.push(file("firemage/environment.sh", script));
        }
        Ok(files)
    }
}
/// Seed disk manifest in write order without contents; mirrors `seed_files` and is
/// checked against it in tests. Assets and secrets appear by reference only.
pub(crate) fn manifest(spec: &VmSpec, restricted: bool) -> Vec<SeedEntry> {
    let entry = |path: String, destination: Option<String>, mode: u32, source: String| SeedEntry {
        path,
        destination,
        mode,
        source,
    };
    let generated = |path: &str| entry(path.into(), None, 0o600, "generated".into());
    let mut entries: Vec<SeedEntry> = spec
        .files
        .iter()
        .map(|file| {
            entry(
                file.path.clone(),
                file.destination.clone(),
                file.mode,
                "inline".into(),
            )
        })
        .collect();
    if spec.web_terminal.is_some() {
        entries.push(entry(
            "firemage/firemage-guest".into(),
            None,
            0o700,
            "guest helper".into(),
        ));
    }
    for (index, attachment) in spec.attachments.iter().enumerate() {
        entries.push(entry(
            format!("firemage/attachments/{index}-{}", attachment.asset_id),
            Some(attachment.destination.clone()),
            attachment.mode,
            format!("asset {}", attachment.asset_id),
        ));
    }
    for (index, attachment) in spec.secret_attachments.iter().enumerate() {
        entries.push(entry(
            format!("firemage/secrets/{index}"),
            Some(attachment.destination.clone()),
            attachment.mode,
            format!("secret {}", attachment.secret),
        ));
    }
    if spec.is_managed_oci() {
        entries.push(generated("firemage/workload.sh"));
    }
    if spec.network.is_some() {
        entries.push(generated("firemage/network.sh"));
        if restricted {
            entries.push(generated("firemage/ca.pem"));
        }
    }
    if !spec.environment.is_empty() || (spec.network.is_some() && restricted) {
        entries.push(generated("firemage/environment.sh"));
    }
    entries
}
fn file(path: &str, content: String) -> BootFile {
    BootFile {
        path: path.into(),
        content,
        encoding: FileEncoding::Utf8,
        destination: None,
        uid: 0,
        gid: 0,
        mode: 0o600,
    }
}

#[cfg(test)]
#[path = "seed_tests.rs"]
mod tests;
