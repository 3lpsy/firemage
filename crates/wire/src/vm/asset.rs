use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Asset {
    Kernel {
        name: String,
    },
    Local {
        path: PathBuf,
    },
    Remote {
        url: String,
        sha256: String,
    },
    Oci {
        image: String,
        #[serde(default = "disk_size")]
        size_mib: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry: Option<crate::RegistryAccess>,
    },
}
fn disk_size() -> u64 {
    2048
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    pub id: String,
    pub asset: Asset,
    #[serde(default)]
    pub read_only: bool,
}
pub fn ensure_guest_path(path: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !path.is_empty()
            && path.len() <= 4096
            && !path.starts_with('/')
            && path.split('/').all(|p| !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))),
        "guest path must be relative, without traversal or special characters"
    );
    Ok(())
}
