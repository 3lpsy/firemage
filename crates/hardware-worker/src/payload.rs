use anyhow::{Result, ensure};
use firemage_hardware_usbmuxd::plist::{self, Value};
use std::{
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};
const SEALS: i32 = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;

pub fn seal(value: &Value) -> Result<(OwnedFd, u32)> {
    let bytes = value.xml();
    seal_bytes(&bytes)
}
pub fn seal_bytes(bytes: &[u8]) -> Result<(OwnedFd, u32)> {
    ensure!(
        bytes.len() <= firemage_hardware_usbmuxd::MAX_REPLY,
        "hardware reply exceeds limit"
    );
    let fd = unsafe {
        libc::memfd_create(
            c"hardware-reply".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    ensure!(fd >= 0, "cannot create private hardware reply");
    let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    file.write_all(bytes)?;
    ensure!(
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, SEALS) } == 0,
        "cannot seal hardware reply"
    );
    Ok((file.into(), bytes.len() as u32))
}
pub fn read(fd: OwnedFd, length: u32) -> Result<Value> {
    plist::parse(&read_bytes(fd, length)?)
}
pub fn read_bytes(fd: OwnedFd, length: u32) -> Result<Vec<u8>> {
    ensure!(
        length as usize <= firemage_hardware_usbmuxd::MAX_REPLY,
        "hardware reply exceeds limit"
    );
    let seals = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) };
    ensure!(
        seals >= 0 && seals & SEALS == SEALS,
        "unsealed hardware reply"
    );
    let mut file = std::fs::File::from(fd);
    ensure!(
        file.metadata()?.len() == u64::from(length),
        "hardware reply length mismatch"
    );
    std::io::Seek::rewind(&mut file)?;
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(u64::from(length)).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "tests/payload_tests.rs"]
mod tests;
