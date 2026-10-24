use super::UsbfsNodeIdentity;
use crate::{DeviceKey, DriverBinding, UsbHost, directory::Directory};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, OpenOptions},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
};

pub struct UsbfsDevice(File);

impl UsbHost {
    /// Return only the selected connection's file; later ioctls cannot follow a reused bus address.
    pub fn open_usbfs(&self, key: &DeviceKey) -> Result<UsbfsDevice> {
        let pin = self.ensure_pin(key)?;
        let node = UsbfsNodeIdentity::capture(self, &pin)?;
        let file = UsbfsDevice::open(self, &pin, &node)?;
        self.ensure_current(key)?;
        Ok(file)
    }
}

impl UsbfsDevice {
    pub(super) fn open(host: &UsbHost, pin: &Directory, node: &UsbfsNodeIdentity) -> Result<Self> {
        let numbers = pin.text("dev")?;
        let (major, minor) = numbers
            .split_once(':')
            .context("invalid USBFS device number")?;
        let (major, minor): (u32, u32) = (major.parse()?, minor.parse()?);
        ensure!(major == 189, "unexpected USBFS character major");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(format!("/dev/bus/usb/{:03}/{:03}", node.bus, node.device))?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.uid() == 0
                && metadata.file_type().is_char_device()
                && metadata.rdev() == libc::makedev(major, minor),
            "USBFS character identity changed"
        );
        let device = Self(file);
        let mut connection = [0u32; 2];
        device.ioctl(0x40085511, connection.as_mut_ptr().cast())?;
        ensure!(
            connection[0] == u32::from(node.device),
            "USBFS connection address changed"
        );
        node.pin(host)?;
        Ok(device)
    }

    /// The caller journals original bindings first and retains the parent port claim throughout.
    pub fn quiesce(&self, bindings: &[DriverBinding]) -> Result<()> {
        ensure_bindings(bindings)?;
        let mut claimed = Vec::new();
        let result = (|| {
            for binding in bindings
                .iter()
                .filter(|binding| binding.interface.is_some())
            {
                let interface = binding.interface.expect("filtered interface");
                let name = binding.driver.as_deref().unwrap_or("");
                let mut request = DisconnectClaim {
                    interface: u32::from(interface),
                    flags: 1,
                    driver: [0; 256],
                };
                request.driver[..name.len()].copy_from_slice(name.as_bytes());
                self.ioctl(0x8108551b, (&mut request as *mut DisconnectClaim).cast())?;
                claimed.push(interface);
            }
            Ok(())
        })();
        let mut released = Ok(());
        for interface in claimed {
            if let Err(error) = self.value(0x80045510, u32::from(interface)) {
                released = Err(error);
            }
        }
        result.and(released)
    }

    pub fn configure(&self, configuration: u8) -> Result<()> {
        self.value(0x80045505, u32::from(configuration))
    }

    /// Probe only an originally bound interface; callers verify the resulting driver and alternate.
    pub fn reconnect(&self, interface: u8) -> Result<()> {
        ensure!(interface < 64, "invalid USBFS interface number");
        let mut request = DriverIoctl {
            interface: i32::from(interface),
            code: 0x5517,
            data: std::ptr::null_mut(),
        };
        self.ioctl(0xc0105512, (&mut request as *mut DriverIoctl).cast())
    }

    pub fn into_fd(self) -> OwnedFd {
        self.0.into()
    }

    pub(super) fn value(&self, command: libc::c_ulong, mut value: u32) -> Result<()> {
        self.ioctl(command, (&mut value as *mut u32).cast())
    }

    fn ioctl(&self, command: libc::c_ulong, pointer: *mut libc::c_void) -> Result<()> {
        if unsafe { libc::ioctl(self.0.as_raw_fd(), command, pointer) } < 0 {
            return Err(std::io::Error::last_os_error()).context("USBFS device operation");
        }
        Ok(())
    }
}

pub(super) fn ensure_bindings(bindings: &[DriverBinding]) -> Result<()> {
    ensure!(bindings.len() <= 65, "USBFS interface count exceeds limit");
    let mut interfaces = std::collections::BTreeSet::new();
    for binding in bindings {
        ensure!(
            interfaces.insert(binding.interface),
            "duplicate USBFS interface binding"
        );
        ensure!(
            binding.interface.is_none_or(|interface| interface < 64),
            "Current host USB configuration uses interface numbers above 63; select another host configuration before attachment"
        );
        ensure!(
            binding.driver.as_deref() != Some("usbfs"),
            "USB interface is owned by another userspace process"
        );
        if let Some(driver) = &binding.driver {
            crate::preflight::ensure_driver_name(driver)?;
        }
    }
    Ok(())
}

#[repr(C)]
pub(super) struct DisconnectClaim {
    pub interface: u32,
    pub flags: u32,
    pub driver: [u8; 256],
}

#[repr(C)]
pub(super) struct DriverIoctl {
    pub interface: i32,
    pub code: i32,
    pub data: *mut libc::c_void,
}
