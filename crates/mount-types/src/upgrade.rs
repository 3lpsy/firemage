use std::{fmt, io};

#[derive(Debug)]
pub struct MountUpgradeRequired;
impl fmt::Display for MountUpgradeRequired {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(
            "mount helper upgrade required; stop and start the VM with the current guest helper",
        )
    }
}
impl std::error::Error for MountUpgradeRequired {}

pub fn mount_upgrade_required() -> io::Error {
    io::Error::other(MountUpgradeRequired)
}

pub fn is_mount_upgrade_required(error: &io::Error) -> bool {
    let mut current: &(dyn std::error::Error + 'static) = error;
    loop {
        if current.is::<MountUpgradeRequired>() {
            return true;
        }
        current = if let Some(error) = current.downcast_ref::<io::Error>() {
            let Some(inner) = error.get_ref() else {
                return false;
            };
            inner
        } else {
            let Some(inner) = current.source() else {
                return false;
            };
            inner
        };
    }
}
