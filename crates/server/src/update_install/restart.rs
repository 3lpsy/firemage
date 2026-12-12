#![allow(unsafe_code)]
use std::{
    ffi::CString,
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::Path,
};

/// Execve returns format errors directly instead of execvp's implicit shell fallback.
pub(super) fn execute(path: &Path, lock: &std::fs::File) -> anyhow::Error {
    match replace_process(path, lock) {
        Ok(()) => unreachable!("successful exec never returns"),
        Err(error) => error,
    }
}
fn replace_process(path: &Path, lock: &std::fs::File) -> anyhow::Result<()> {
    let executable = CString::new(path.as_os_str().as_bytes())?;
    let arguments = std::env::args_os()
        .map(|arg| CString::new(arg.as_bytes()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut environment = Vec::new();
    for (name, value) in std::env::vars_os() {
        if name == "FIREMAGE_UPDATE_LOCK_FD" {
            continue;
        }
        let mut item = name.as_bytes().to_vec();
        item.push(b'=');
        item.extend_from_slice(value.as_bytes());
        environment.push(CString::new(item)?);
    }
    environment.push(CString::new(format!(
        "FIREMAGE_UPDATE_LOCK_FD={}",
        lock.as_raw_fd()
    ))?);
    let mut argv = arguments
        .iter()
        .map(|value| value.as_ptr())
        .collect::<Vec<_>>();
    argv.push(std::ptr::null());
    let mut envp = environment
        .iter()
        .map(|value| value.as_ptr())
        .collect::<Vec<_>>();
    envp.push(std::ptr::null());
    unsafe {
        libc::execve(executable.as_ptr(), argv.as_ptr(), envp.as_ptr());
    }
    Err(std::io::Error::last_os_error().into())
}
