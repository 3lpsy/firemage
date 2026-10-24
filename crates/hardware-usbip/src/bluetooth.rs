use crate::{DeviceKey, UsbHost, directory::Directory};
use anyhow::{Result, ensure};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

type Identity = (u64, u64);

struct Link {
    path: PathBuf,
    target: PathBuf,
    identity: Identity,
}

struct Correlation {
    nodes: Vec<Directory>,
    links: Vec<Link>,
    device: Option<DeviceKey>,
}

impl UsbHost {
    /// Map an index resolved from authenticated BlueZ state; None means verified non-USB ancestry.
    /// The caller must revalidate the BlueZ adapter observation before committing its physical claim.
    pub fn bluetooth_device(&self, index: u16) -> Result<Option<DeviceKey>> {
        let correlation = correlate(self, index)?;
        correlation.ensure_current(self)?;
        Ok(correlation.device)
    }
}

impl Correlation {
    fn ensure_current(&self, host: &UsbHost) -> Result<()> {
        for original in &self.nodes {
            let current = trusted_directory(host, &original.path)?;
            ensure!(
                identity(&current.metadata()?) == identity(&original.metadata()?),
                "Bluetooth ancestry changed"
            );
        }
        for original in &self.links {
            let current = link(host, &original.path)?
                .ok_or_else(|| anyhow::anyhow!("Bluetooth ancestry link disappeared"))?;
            ensure!(
                current.identity == original.identity && current.target == original.target,
                "Bluetooth ancestry link changed"
            );
        }
        if let Some(key) = &self.device {
            host.ensure_current(key)?;
        }
        Ok(())
    }
}

// Pin every traversed kernel node and symlink, then validate them again before returning the USB key.
fn correlate(host: &UsbHost, index: u16) -> Result<Correlation> {
    let class = trusted_directory(host, &host.sysfs.join("class/bluetooth"))?;
    let name = format!("hci{index}");
    let adapter = link(host, &class.path.join(&name))?
        .ok_or_else(|| anyhow::anyhow!("Bluetooth kernel adapter is unavailable"))?;
    let root = host.sysfs.join("devices");
    ensure!(
        adapter.target.starts_with(&root)
            && adapter
                .target
                .file_name()
                .is_some_and(|value| value == name.as_str()),
        "Bluetooth adapter escaped its kernel device ancestry"
    );
    let mut current = adapter.target.clone();
    let class_path = class.path.clone();
    let mut result = Correlation {
        nodes: vec![class],
        links: vec![adapter],
        device: None,
    };
    for depth in 0..64 {
        ensure!(
            current.starts_with(&root),
            "Bluetooth ancestry escaped kernel devices"
        );
        let node = trusted_directory(host, &current)?;
        let subsystem = link(host, &node.path.join("subsystem"))?;
        if depth == 0 {
            ensure!(
                subsystem
                    .as_ref()
                    .is_some_and(|link| link.target == class_path),
                "Bluetooth adapter class is unavailable"
            );
        }
        let is_usb = subsystem
            .as_ref()
            .is_some_and(|link| link.target == host.sysfs.join("bus/usb"));
        let event = node.optional_text("uevent")?.unwrap_or_default();
        let kinds: Vec<_> = event
            .lines()
            .filter_map(|line| line.strip_prefix("DEVTYPE="))
            .collect();
        ensure!(kinds.len() <= 1, "ambiguous Bluetooth ancestor device type");
        let kind = kinds.first().copied();
        if matches!(kind, Some("usb_device" | "usb_interface")) {
            ensure!(is_usb, "USB ancestor lost its kernel subsystem");
        }
        if let Some(subsystem) = subsystem {
            result.links.push(subsystem);
        }
        if is_usb {
            ensure!(
                matches!(kind, Some("usb_device" | "usb_interface")),
                "USB ancestor has no recognized device type"
            );
            if kind == Some("usb_device") {
                let bus_id = current
                    .file_name()
                    .and_then(|value| value.to_str())
                    .ok_or_else(|| anyhow::anyhow!("invalid USB ancestry identity"))?;
                ensure!(
                    crate::model::is_bus_id(bus_id),
                    "Bluetooth adapter has no physical USB device"
                );
                let key = crate::inventory::read_key(host, &node, bus_id)?;
                let selected = host.ensure_pin(&key)?;
                ensure!(
                    identity(&selected.metadata()?) == identity(&node.metadata()?),
                    "USB ancestry does not match inventory"
                );
                result.device = Some(key);
                result.nodes.push(node);
                return Ok(result);
            }
        }
        result.nodes.push(node);
        if current == root {
            return Ok(result);
        }
        current = current
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Bluetooth ancestry is incomplete"))?
            .into();
    }
    anyhow::bail!("Bluetooth ancestry exceeds limit")
}

fn identity(metadata: &fs::Metadata) -> Identity {
    (metadata.dev(), metadata.ino())
}

fn trusted_directory(host: &UsbHost, path: &Path) -> Result<Directory> {
    let directory = Directory::open(path)?;
    if host.is_fixture {
        let metadata = directory.metadata()?;
        ensure!(
            metadata.uid() == fs::metadata(&host.sysfs)?.uid() && metadata.mode() & 0o022 == 0,
            "Bluetooth ancestry requires trusted owner and write permissions"
        );
    } else {
        directory.ensure_sysfs()?;
    }
    Ok(directory)
}

fn link(host: &UsbHost, path: &Path) -> Result<Option<Link>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let owner = if host.is_fixture {
        fs::metadata(&host.sysfs)?.uid()
    } else {
        0
    };
    ensure!(
        metadata.file_type().is_symlink() && metadata.uid() == owner,
        "Bluetooth ancestry link is not kernel-owned"
    );
    let target = path.canonicalize()?;
    ensure!(
        target.starts_with(&host.sysfs)
            && target.components().count() <= host.sysfs.components().count() + 64,
        "Bluetooth ancestry link escaped bounded sysfs"
    );
    trusted_directory(host, &target)?;
    Ok(Some(Link {
        path: path.into(),
        target,
        identity: identity(&metadata),
    }))
}

#[cfg(test)]
#[path = "tests/bluetooth_tests.rs"]
mod tests;
