use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection: Option<crate::OutboundConnection>,
    },
    Oci {
        image: String,
        #[serde(default = "disk_size")]
        size_mib: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry: Option<crate::RegistryAccess>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection: Option<crate::OutboundConnection>,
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
    firemage_errors::ensure_valid!(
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

impl Asset {
    pub fn connection(&self) -> Option<&crate::OutboundConnection> {
        match self {
            Self::Remote { connection, .. } | Self::Oci { connection, .. } => connection.as_ref(),
            _ => None,
        }
    }
}

impl crate::VmSpec {
    pub fn resource_connections(&self) -> impl Iterator<Item = &crate::OutboundConnection> {
        self.kernel
            .iter()
            .chain(self.rootfs.iter())
            .chain(self.initrd.iter())
            .chain(self.drives.iter().map(|drive| &drive.asset))
            .filter_map(Asset::connection)
    }

    pub fn map_resource_proxies(
        &mut self,
        mut map: impl FnMut(&str) -> anyhow::Result<String>,
    ) -> anyhow::Result<()> {
        for asset in self
            .kernel
            .iter_mut()
            .chain(self.rootfs.iter_mut())
            .chain(self.initrd.iter_mut())
            .chain(self.drives.iter_mut().map(|drive| &mut drive.asset))
        {
            let connection = match asset {
                Asset::Remote { connection, .. } | Asset::Oci { connection, .. } => connection,
                _ => continue,
            };
            if let Some(crate::OutboundConnection {
                route: crate::OutboundRoute::Proxy { proxy },
                ..
            }) = connection
            {
                *proxy = map(proxy)?;
            }
        }
        Ok(())
    }
}
