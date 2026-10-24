use crate::{
    Config, Server,
    redaction::{preserve, redact},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Mutex};

#[derive(Debug, Serialize)]
pub struct ConfigView {
    pub updater_key_fingerprint: Option<String>,
    pub toml: String,
    pub revision: String,
    pub effective: serde_json::Value,
    pub effective_after_restart: serde_json::Value,
    pub overrides: Vec<String>,
    pub restart_required: Vec<String>,
    pub writable: bool,
    pub host_only: Vec<String>,
    pub fields: Vec<crate::ServerField>,
    pub changed_fields: Vec<String>,
}
impl ConfigView {
    /// Parses the redacted saved draft; secret placeholders remain placeholders.
    pub fn server_draft(&self) -> anyhow::Result<Server> {
        let config: Config = toml::from_str(&self.toml)
            .map_err(|_| anyhow::anyhow!("invalid configuration draft"))?;
        Ok(config.server)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigEdit {
    pub toml: String,
    pub revision: String,
}
pub struct ManagedConfig {
    path: Option<PathBuf>,
    overrides: Server,
    startup: Server,
    current: Mutex<Server>,
}
#[derive(Debug)]
pub struct RevisionConflict;
impl std::fmt::Display for RevisionConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("configuration changed; reload before saving")
    }
}
impl std::error::Error for RevisionConflict {}
impl ManagedConfig {
    pub fn new(path: Option<PathBuf>, overrides: Server, effective: Server) -> Self {
        Self {
            path,
            overrides,
            startup: effective.clone(),
            current: Mutex::new(effective),
        }
    }
    pub fn snapshot(&self) -> Server {
        self.current.lock().expect("configuration lock").clone()
    }
    fn source(&self) -> anyhow::Result<String> {
        match &self.path {
            Some(path) => match std::fs::read_to_string(path) {
                Ok(text) => Ok(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    Ok("[server]\n".into())
                }
                Err(error) => Err(error.into()),
            },
            None => Ok(toml::to_string(&Config {
                server: self.startup.clone(),
                ..Default::default()
            })?),
        }
    }
    pub fn view(&self) -> anyhow::Result<ConfigView> {
        let current = self.current.lock().expect("configuration lock");
        self.describe(&self.source()?, &current)
    }
    fn describe(&self, source: &str, current: &Server) -> anyhow::Result<ConfigView> {
        let config: Config =
            toml::from_str(source).map_err(|_| anyhow::anyhow!("invalid configuration TOML"))?;
        let resolved = self.overrides.clone().merge(config.server);
        let startup = normalized(&self.startup)?;
        let mut pending = normalized(&resolved)?;
        let restart_required = pending
            .as_object()
            .expect("server object")
            .iter()
            .filter(|(key, value)| {
                key.as_str() != "session_ttl" && startup.get(key.as_str()) != Some(*value)
            })
            .map(|(key, _)| key.clone())
            .collect();
        let overrides = serde_json::to_value(&self.overrides)?
            .as_object()
            .expect("server object")
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(key, _)| key.clone())
            .collect();
        let mut document: toml::Value =
            toml::from_str(source).map_err(|_| anyhow::anyhow!("invalid configuration TOML"))?;
        redact(&mut document);
        let mut effective = normalized(current)?;
        crate::redaction::redact_json(&mut effective);
        crate::redaction::redact_json(&mut pending);
        let mut fields = startup
            .as_object()
            .expect("server object")
            .keys()
            .map(|name| crate::server_field(name))
            .collect::<anyhow::Result<Vec<_>>>()?;
        fields.push(crate::server_field("updater.public_key")?);
        Ok(ConfigView {
            updater_key_fingerprint: firemage_update::fingerprint(current.updater().key()).ok(),
            toml: toml::to_string_pretty(&document)?,
            revision: format!("{:x}", Sha256::digest(source)),
            effective,
            effective_after_restart: pending,
            overrides,
            restart_required,
            writable: self.path.is_some(),
            host_only: fields
                .iter()
                .filter(|field| field.access == crate::FieldAccess::Locked)
                .map(|field| field.name.clone())
                .collect(),
            fields,
            changed_fields: Vec::new(),
        })
    }
    pub fn edit(&self, input: ConfigEdit, save: bool) -> anyhow::Result<ConfigView> {
        anyhow::ensure!(
            input.toml.len() <= 1024 * 1024,
            "configuration exceeds 1 MiB"
        );
        let mut current = self.current.lock().expect("configuration lock");
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("configuration has no writable file"))?;
        let _lock = if save {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            use std::os::unix::fs::OpenOptionsExt;
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(path.with_extension("lock"))?;
            lock.try_lock()
                .map_err(|_| anyhow::anyhow!("configuration is being edited; retry"))?;
            Some(lock)
        } else {
            None
        };
        let source = self.source()?;
        if input.revision != format!("{:x}", Sha256::digest(&source)) {
            return Err(RevisionConflict.into());
        }
        let original: toml::Value = toml::from_str(&source)
            .map_err(|_| anyhow::anyhow!("invalid existing configuration"))?;
        let mut next: toml::Value = toml::from_str(&input.toml)
            .map_err(|_| anyhow::anyhow!("invalid configuration TOML"))?;
        preserve(&mut next, &original)?;
        anyhow::ensure!(
            original
                .get("server")
                .and_then(|v| v.get("updater"))
                .and_then(|v| v.get("public_key"))
                == next
                    .get("server")
                    .and_then(|v| v.get("updater"))
                    .and_then(|v| v.get("public_key")),
            "updater.public_key is host-managed; edit it on the server"
        );
        let text = toml::to_string_pretty(&next)?;
        let config: Config = toml::from_str(&text)
            .map_err(|_| anyhow::anyhow!("invalid or unknown configuration field"))?;
        // File values win here so masked values are checked; omitted companion fields may use overrides.
        config
            .server
            .clone()
            .merge(self.overrides.clone())
            .validate()?;
        let effective = self.overrides.clone().merge(config.server);
        effective.validate()?;
        let previous_config: Config = firemage_redact::from_toml(&source)?;
        let previous_effective = self.overrides.clone().merge(previous_config.server);
        anyhow::ensure!(
            previous_effective.updater().key() == effective.updater().key(),
            "updater.public_key is host-managed; edit it on the server"
        );
        // Compare file values before overrides so a masked edit cannot weaken a later restart.
        let previous: Config = firemage_redact::from_toml(&source)?;
        let following: Config = firemage_redact::from_toml(&text)?;
        let previous = normalized(&previous.server)?;
        let following = normalized(&following.server)?;
        for (field, value) in previous.as_object().expect("server object") {
            anyhow::ensure!(
                crate::server_field(field)?.access == crate::FieldAccess::Editable
                    || following[field] == *value,
                "{field} is host-managed; edit it on the server through TOML, environment, or CLI"
            );
        }
        anyhow::ensure!(
            original.get("client") == next.get("client"),
            "client configuration is host-managed and cannot be edited through the API"
        );
        if save {
            crate::write_private(path, text.as_bytes())?;
            current.session_ttl = effective.session_ttl;
        }
        let mut result = self.describe(&text, &current)?;
        result.changed_fields = following
            .as_object()
            .expect("server object")
            .iter()
            .filter(|(field, value)| previous.get(field.as_str()) != Some(*value))
            .map(|(field, _)| field.clone())
            .collect();
        if !save {
            result.revision = input.revision;
        }
        Ok(result)
    }
}
fn normalized(config: &Server) -> anyhow::Result<serde_json::Value> {
    let mut config = config.clone();
    config.updater = Some(config.updater());
    let directory = config.data_dir();
    config.data_dir = Some(if directory.is_absolute() {
        directory
    } else {
        std::env::current_dir()?.join(directory)
    });
    config.database = Some(config.database());
    config.kernel_dir = Some(config.kernel_dir());
    config.asset_dir = Some(config.asset_dir());
    config.asset_max_bytes = Some(config.asset_max_bytes());
    config.snapshot_dir = Some(config.snapshot_dir());
    config.snapshot_max_bytes = Some(config.snapshot_max_bytes());
    config.network_route_table = Some(config.network_route_table());
    config.network_rule_priority = Some(config.network_rule_priority());
    config.network_max_rows = Some(config.network_max_rows());
    config.network_pcap_max_bytes = Some(config.network_pcap_max_bytes());
    config.network_pcap_full = Some(config.network_pcap_full());
    config.serial_max_bytes = Some(config.serial_max_bytes());
    config.oci_cache_max_bytes = Some(config.oci_cache_max_bytes());
    config.extraction_isolation = Some(config.extraction_isolation());
    config.session_ttl = Some(config.session_ttl()? as u64);
    config.api_token_max_ttl = Some(config.api_token_max_ttl()? as u64);
    if config.unix_socket.is_none() && config.listen.is_none() {
        config.listen = Some(crate::DEFAULT_LISTEN.into());
    }
    config
        .firecracker
        .get_or_insert_with(|| "firecracker".into());
    config.firecracker_args.get_or_insert_with(Vec::new);
    Ok(serde_json::to_value(config)?)
}
