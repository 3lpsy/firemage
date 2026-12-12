use crate::Runtime;
use firemage_wire::{BootFile, EnvironmentValue, FileEncoding, VmSpec};
use std::collections::BTreeMap;

mod seed_manifest;
pub(crate) use seed_manifest::manifest;

/// Guest `no_proxy` on firemage-only networks unless the spec sets one.
const LOOPBACK_NO_PROXY: &str = "localhost,127.0.0.1,::1";

impl Runtime {
    #[cfg(test)]
    pub(crate) async fn seed_files(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Vec<BootFile>> {
        self.seed_files_with_network(owner, spec, Some("02:00:00:00:00:01"), &Default::default())
            .await
            .map(|(files, _)| files)
    }
    /// Seed files and the userdata script, inline or read from its asset under the lock.
    /// `hardware` holds the guest hardware variables; set values join environment.sh after
    /// the spec's own, which win.
    pub(crate) async fn seed_files_with_network(
        &self,
        owner: &str,
        spec: &VmSpec,
        gateway_mac: Option<&str>,
        hardware: &BTreeMap<String, Option<String>>,
    ) -> anyhow::Result<(Vec<BootFile>, Option<String>)> {
        let mut files = spec.files.clone();
        // Guest mount helpers re-hash every file at the host's audit interval.
        let audit = self
            .config
            .mount_policy()
            .audit_interval()
            .as_secs()
            .to_string();
        if spec.is_guest_agent_injected() {
            files.push(self.guest_binary_file().await?);
        }
        if let Some(terminal) = &spec.web_terminal {
            let config = terminal.config(!spec.mounts.is_empty(), firemage_wire::main_config(spec));
            files.push(file(
                "firemage/terminal.json",
                serde_json::to_string(&config)?,
            ));
        }
        if !spec.mounts.is_empty() {
            let mut bindings = Vec::new();
            for attachment in &spec.mounts {
                bindings.push(self.guest_attachment_config(owner, attachment).await?);
            }
            files.push(file(
                "firemage/mounts.json",
                serde_json::to_string(&bindings)?,
            ));
            files.push(file(
                "firemage/mount-workload.sh",
                crate::mounts::workload_script(),
            ));
            files.push(file("firemage/mount-audit-seconds", audit.clone()));
            if spec.web_terminal.is_some() {
                files.push(file("firemage/terminal-enabled", String::new()));
            }
        }
        if crate::guest_control::is_provisioned(spec) {
            let mounts = files
                .iter()
                .find(|entry| entry.path == "firemage/mounts.json")
                .map(|entry| {
                    serde_json::from_str::<Vec<firemage_mount_types::GuestAttachmentConfig>>(
                        &entry.content,
                    )
                })
                .transpose()?
                .unwrap_or_default()
                .into_iter()
                .map(|config| firemage_guest_control_protocol::Binding {
                    generation: 1,
                    config,
                })
                .collect();
            let config = firemage_guest_control_protocol::Config {
                generation: 0,
                mounts,
                terminal: spec
                    .web_terminal
                    .as_ref()
                    .map(|terminal| terminal.config(true, firemage_wire::main_config(spec))),
            };
            config.ensure_valid()?;
            files.push(file(
                "firemage/control.json",
                String::from_utf8(firemage_guest_control_protocol::encode(&config)?)?,
            ));
            if spec.mounts.is_empty() {
                files.push(file(
                    "firemage/mount-workload.sh",
                    crate::mounts::workload_script(),
                ));
                files.push(file("firemage/mount-audit-seconds", audit));
            }
            if spec.web_terminal.is_some() || !spec.mounts.is_empty() {
                files.push(file("firemage/control-required", String::new()));
            }
        }
        if !spec.volumes.is_empty() {
            let volumes: Vec<_> = spec
                .volumes
                .iter()
                .map(firemage_wire::Volume::guest)
                .collect();
            files.push(file(
                firemage_guest_protocol::VOLUMES_FILE,
                serde_json::to_string(&volumes)?,
            ));
        }
        let (attachments, userdata_asset) = self.assets().attachment_files(owner, spec).await?;
        files.extend(attachments);
        files.extend(self.secret_attachment_files(owner, spec).await?);
        if spec.is_managed_oci()
            && files
                .iter()
                .any(|file| file.path == "firemage/assets.json" || file.destination.is_some())
            && !files
                .iter()
                .any(|file| file.path == "firemage/firemage-guest")
        {
            files.push(self.guest_binary_file().await?);
        }
        if spec.is_managed_oci() {
            files.push(file(
                "firemage/workload.sh",
                crate::workload::script(
                    spec.kind(),
                    spec.workload.as_ref().and_then(|w| w.command.as_deref()),
                    spec.workload.as_ref().is_some_and(|w| w.tty),
                ),
            ));
        }
        let mut values = BTreeMap::new();
        for (name, value) in &spec.environment {
            values.insert(
                name.clone(),
                match value {
                    EnvironmentValue::Plain(value) => value.clone(),
                    EnvironmentValue::Secret { secret } => self
                        .secrets()
                        .await?
                        .resolve(owner, secret)
                        .await?
                        .into_inner(),
                },
            );
        }
        for (name, value) in hardware {
            if let Some(value) = value {
                values.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
        if let Some(net) = &spec.network {
            let row = firemage_queries::network(&self.db, owner, &net.network).await?;
            let network: firemage_wire::NetworkSpec = serde_json::from_str(&row.spec)?;
            files.extend(crate::seed_network::files(
                &network,
                net,
                gateway_mac,
                spec.guest_agent_path(),
            )?);
            if matches!(network.policy, firemage_wire::NetworkPolicy::FiremageOnly) {
                let port = spec.guest_proxy_port();
                let gateway = network.identity(net)?.primary().gateway();
                let proxy = format!("http://{}", std::net::SocketAddr::new(gateway, port));
                let egress = self.configured_egress(owner, spec).await?;
                if let Some(listener) = egress
                    .as_ref()
                    .and_then(|policy| policy.socks_listener.as_ref())
                {
                    let endpoint = format!(
                        "socks5h://{}",
                        std::net::SocketAddr::new(gateway, listener.port)
                    );
                    values.insert("FIREMAGE_SOCKS5_PROXY".into(), endpoint.clone());
                    files.push(BootFile{mode:0o644,..file("firemage/socks.json",serde_json::json!({"endpoint":endpoint,"tcp":listener.tcp,"udp":listener.udp}).to_string())});
                }
                for name in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY"] {
                    values.insert(name.into(), proxy.clone());
                }
                // Only no_proxy defers to the spec; a one-sided value is mirrored to the other case.
                let no_proxy = values
                    .get("no_proxy")
                    .or_else(|| values.get("NO_PROXY"))
                    .cloned()
                    .unwrap_or_else(|| LOOPBACK_NO_PROXY.into());
                for name in ["no_proxy", "NO_PROXY"] {
                    values
                        .entry(name.into())
                        .or_insert_with(|| no_proxy.clone());
                }
                for name in [
                    "SSL_CERT_FILE",
                    "REQUESTS_CA_BUNDLE",
                    "NODE_EXTRA_CA_CERTS",
                    "CURL_CA_BUNDLE",
                ] {
                    values.insert(name.into(), "/firemage/input/firemage/ca.pem".into());
                }
                // Public certificate; the seed builder makes it readable to non-root users.
                files.push(BootFile {
                    mode: 0o644,
                    ..file("firemage/ca.pem", self.egress().await?.ca_certificate_pem())
                });
                if spec.is_managed_oci() {
                    files.push(file(
                        crate::seed_trust::TRUST_SCRIPT,
                        crate::seed_trust::script(""),
                    ));
                }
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
        tracing::debug!(
            log_source = "agent",
            files = files.len(),
            agent = spec.is_guest_agent_injected(),
            mounts = spec.mounts.len(),
            "guest seed files built"
        );
        Ok((files, spec.userdata.clone().or(userdata_asset)))
    }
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
mod tests;
