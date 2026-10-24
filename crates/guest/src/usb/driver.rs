use super::{
    ports::{self, Port},
    sysfs::Directory,
    topology,
};
use firemage_guest_control_protocol::{MAX_USB_ATTACHMENTS, UsbPrepare};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Write},
    os::fd::AsRawFd,
    path::Path,
};

pub(super) struct Driver {
    pub(super) directory: Directory,
    pub(super) platform: Directory,
}

impl Driver {
    pub(super) fn open() -> io::Result<Self> {
        let platform = Directory::open(Path::new("/sys/devices/platform"), 0)?;
        let directory = platform.child("vhci_hcd.0")
            .map_err(|_| io::Error::other("Raw USB requires a guest kernel with USB/IP VHCI support; select a compatible kernel and restart this VM"))?;
        let driver = Self {
            directory,
            platform,
        };
        driver.directory.attribute("attach", true)?;
        driver.directory.attribute("detach", true)?;
        Ok(driver)
    }

    pub(super) fn ports(&self) -> io::Result<BTreeMap<u32, Port>> {
        let count = self
            .directory
            .read("nports", 32)?
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|count| (1..=4096).contains(count))
            .ok_or_else(|| io::Error::other("invalid USB/IP VHCI port count"))?;
        let mut ports = ports::parse(&self.directory.read("status", 65536)?)?;
        let per_controller = ports.len();
        if !count.is_multiple_of(per_controller) || count / per_controller > 256 {
            return Err(io::Error::other("invalid USB/IP VHCI controller count"));
        }
        for index in 1..count / per_controller {
            let next = ports::parse(&self.directory.read(&format!("status.{index}"), 65536)?)?;
            if next.len() != per_controller {
                return Err(io::Error::other("inconsistent USB/IP VHCI controllers"));
            }
            for (number, port) in next {
                if ports.insert(number, port).is_some() {
                    return Err(io::Error::other("duplicate USB/IP VHCI port"));
                }
            }
        }
        if ports.len() != count || ports.keys().copied().ne(0..count as u32) {
            return Err(io::Error::other("incomplete USB/IP VHCI port inventory"));
        }
        topology::available(&self.platform, &mut ports, per_controller)?;
        Ok(ports)
    }

    pub(super) fn attach(&self, port: u32, socket: &File, request: &UsbPrepare) -> io::Result<()> {
        self.directory.attribute("attach", true)?.write_all(
            format!(
                "{port} {} {} {}",
                socket.as_raw_fd(),
                request.devid,
                request.speed.kernel_value()
            )
            .as_bytes(),
        )
    }

    pub(super) fn detach(&self, port: u32) -> io::Result<()> {
        self.directory
            .attribute("detach", true)?
            .write_all(port.to_string().as_bytes())
    }
}

pub(super) fn capacity(ports: &BTreeMap<u32, Port>) -> usize {
    ports.len().min(MAX_USB_ATTACHMENTS)
}
