use clap::Args;
use firemage_wire::{EnvironmentValue, MonitoringLevel, MonitoringSpec, RunOverrides};
use std::{collections::BTreeMap, path::PathBuf};

/// Per-run overrides for `vm start` and `vm create --start` on Job VMs; nothing set means none.
#[derive(Args, Clone, Default)]
pub struct StartOverrides {
    /// Command override as a JSON array of arguments.
    #[arg(long)]
    pub command: Option<String>,
    /// Environment entry KEY=VALUE, merged over the VM environment.
    #[arg(long = "env")]
    pub environment: Vec<String>,
    /// Environment entry KEY=SECRET_NAME resolved from your vault.
    #[arg(long = "secret-env")]
    pub secret_environment: Vec<String>,
    /// Userdata shell script file.
    #[arg(long)]
    pub userdata: Option<PathBuf>,
    /// Metadata TOML file served through MMDS.
    #[arg(long)]
    pub metadata: Option<PathBuf>,
    #[arg(long)]
    pub vcpus: Option<u8>,
    #[arg(long)]
    pub memory: Option<u32>,
    /// Network monitoring for this run: off, metadata or pcap.
    #[arg(long, value_parser = ["off", "metadata", "pcap"])]
    pub monitor: Option<String>,
}

impl StartOverrides {
    pub fn build(self) -> anyhow::Result<Option<RunOverrides>> {
        let mut environment = BTreeMap::new();
        for entry in &self.environment {
            let (key, value) = split(entry)?;
            environment.insert(key.to_owned(), EnvironmentValue::Plain(value.to_owned()));
        }
        for entry in &self.secret_environment {
            let (key, secret) = split(entry)?;
            environment.insert(
                key.to_owned(),
                EnvironmentValue::Secret {
                    secret: secret.to_owned(),
                },
            );
        }
        let overrides = RunOverrides {
            command: self
                .command
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?,
            environment: (!environment.is_empty()).then_some(environment),
            userdata: self
                .userdata
                .as_deref()
                .map(std::fs::read_to_string)
                .transpose()?,
            metadata: self.metadata.as_deref().map(crate::toml_file).transpose()?,
            vcpus: self.vcpus,
            memory_mib: self.memory,
            monitoring: self.monitor.as_deref().map(monitoring).transpose()?,
        };
        overrides.validate()?;
        Ok((!overrides.is_empty()).then_some(overrides))
    }
}

/// `off`, `metadata` or `pcap` as a monitoring spec.
pub fn monitoring(value: &str) -> anyhow::Result<MonitoringSpec> {
    Ok(match value {
        "off" => MonitoringSpec::default(),
        level => MonitoringSpec {
            network: true,
            level: MonitoringLevel::parse(level)?,
        },
    })
}

/// `KEY=VALUE` with a non-empty key; shared with the `vm create --env` flags.
pub fn split(entry: &str) -> anyhow::Result<(&str, &str)> {
    entry
        .split_once('=')
        .filter(|(key, _)| !key.is_empty())
        .ok_or_else(|| anyhow::anyhow!("environment entries must be KEY=VALUE"))
}
