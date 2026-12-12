use crate::normalized::{normalized, server_fields};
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
    /// Keep every host-managed field and the client table from the current file, so a caller
    /// can declare only the editable fields.
    #[serde(default)]
    pub keep_host_managed: bool,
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
    fn current(&self) -> std::sync::MutexGuard<'_, Server> {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub fn snapshot(&self) -> Server {
        self.current().clone()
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
        let current = self.current();
        self.describe(&self.source()?, &current)
    }
    fn describe(&self, source: &str, current: &Server) -> anyhow::Result<ConfigView> {
        let config: Config =
            toml::from_str(source).map_err(|_| anyhow::anyhow!("invalid configuration TOML"))?;
        let resolved = self.overrides.clone().merge(config.server);
        let startup = normalized(&self.startup)?;
        let mut pending = normalized(&resolved)?;
        let restart_required = server_fields(&pending)?
            .iter()
            .filter(|(key, value)| {
                key.as_str() != "session_ttl" && startup.get(key.as_str()) != Some(*value)
            })
            .map(|(key, _)| key.clone())
            .collect();
        let overrides = server_fields(&serde_json::to_value(&self.overrides)?)?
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
        let mut fields = server_fields(&startup)?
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
        firemage_errors::ensure_valid!(
            input.toml.len() <= 1024 * 1024,
            "configuration exceeds 1 MiB"
        );
        let mut current = self.current();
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
                .open(crate::lock_path(path))?;
            lock.try_lock().map_err(|_| {
                firemage_errors::unavailable!("configuration is being edited; retry")
            })?;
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
            .map_err(|_| firemage_errors::invalid!("invalid configuration TOML"))?;
        if input.keep_host_managed {
            crate::host_managed::keep(&mut next, &original)?;
        }
        preserve(&mut next, &original)?;
        firemage_errors::ensure_valid!(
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
            .map_err(|_| firemage_errors::invalid!("invalid or unknown configuration field"))?;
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
        firemage_errors::ensure_valid!(
            previous_effective.updater().key() == effective.updater().key(),
            "updater.public_key is host-managed; edit it on the server"
        );
        // Compare file values before overrides so a masked edit cannot weaken a later restart.
        let previous: Config = firemage_redact::from_toml(&source)?;
        let following: Config = firemage_redact::from_toml(&text)?;
        let previous = normalized(&previous.server)?;
        let following = normalized(&following.server)?;
        for (field, value) in server_fields(&previous)? {
            firemage_errors::ensure_valid!(
                crate::server_field(field)?.access == crate::FieldAccess::Editable
                    || following[field] == *value,
                "{field} is host-managed; edit it on the server through TOML, environment, or CLI"
            );
        }
        firemage_errors::ensure_valid!(
            original.get("client") == next.get("client"),
            "client configuration is host-managed and cannot be edited through the API"
        );
        if save {
            crate::write_private(path, text.as_bytes())?;
            current.session_ttl = effective.session_ttl;
        }
        let mut result = self.describe(&text, &current)?;
        result.changed_fields = server_fields(&following)?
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
