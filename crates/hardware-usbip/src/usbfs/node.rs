use crate::{UsbHost, directory::Directory};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbfsNodeIdentity {
    pub boot: uuid::Uuid,
    pub path: String,
    pub bus: u16,
    pub device: u16,
    pub inode: u64,
    pub filesystem: u64,
    pub descriptor_sha256: String,
}

impl UsbfsNodeIdentity {
    pub fn ensure_valid(&self) -> Result<()> {
        ensure!(
            !self.boot.is_nil()
                && self.bus > 0
                && self.device > 0
                && self.device < 128
                && self.inode > 0
                && self.descriptor_sha256.len() == 64
                && self
                    .descriptor_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "invalid USBFS node identity"
        );
        ensure!(
            !self.path.is_empty()
                && self.path.len() <= 1024
                && !self.path.starts_with('/')
                && !self.path.ends_with('/')
                && !self.path.contains("//")
                && !self.path.chars().any(char::is_control)
                && self.path.split('/').all(|part| part != "." && part != "..")
                && Path::new(&self.path).components().count() <= 32
                && Path::new(&self.path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "invalid USBFS node path"
        );
        Ok(())
    }

    pub(super) fn capture(host: &UsbHost, pin: &Directory) -> Result<Self> {
        let metadata = pin.metadata()?;
        let value = Self {
            boot: host.boot,
            path: pin
                .path
                .strip_prefix(host.sysfs.join("devices"))?
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("invalid USB node path"))?
                .into(),
            bus: u16::try_from(pin.number("busnum", 10)?)?,
            device: u16::try_from(pin.number("devnum", 10)?)?,
            inode: metadata.ino(),
            filesystem: metadata.dev(),
            descriptor_sha256: hex::encode(Sha256::digest(
                pin.read("descriptors", firemage_usbip_protocol::MAX_DESCRIPTOR_BYTES)?,
            )),
        };
        value.ensure_valid()?;
        Ok(value)
    }

    pub(super) fn pin(&self, host: &UsbHost) -> Result<Directory> {
        self.ensure_valid()?;
        ensure!(
            self.boot == host.boot,
            "USBFS node belongs to another host boot"
        );
        let path = host.sysfs.join("devices").join(&self.path);
        ensure!(
            path.canonicalize()? == path,
            "USBFS node path was redirected"
        );
        let pin = Directory::open(&path)?;
        if !host.is_fixture {
            pin.ensure_sysfs()?;
        }
        ensure!(
            Self::capture(host, &pin)? == *self,
            "USBFS node observation changed"
        );
        Ok(pin)
    }
}
