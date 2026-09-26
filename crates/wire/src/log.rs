use serde::{Deserialize, Serialize};

/// A VM log file: guest serial output, Firecracker diagnostics, or the pre-split `console.log`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogStream {
    Serial,
    Firecracker,
    Legacy,
}
impl LogStream {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Serial => "serial.log",
            Self::Firecracker => "firecracker.log",
            Self::Legacy => "console.log",
        }
    }
}
impl std::str::FromStr for LogStream {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> anyhow::Result<Self> {
        serde_json::from_value(serde_json::Value::String(value.into()))
            .map_err(|_| anyhow::anyhow!("log stream must be serial, firecracker or legacy"))
    }
}

/// One window of a log file; `offset` is where the next read continues.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogPage {
    pub text: String,
    pub stderr: String,
    pub base64: String,
    pub offset: u64,
    pub reset: bool,
    pub stream: LogStream,
    pub legacy_available: bool,
}

/// Exported portable VM configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VmConfigExport {
    pub toml: String,
}
