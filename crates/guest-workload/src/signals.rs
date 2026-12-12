#![allow(unsafe_code)]
use std::{
    io,
    sync::atomic::{AtomicI32, Ordering},
};

static REQUESTED: AtomicI32 = AtomicI32::new(0);

extern "C" fn request(signal: libc::c_int) {
    let _ = REQUESTED.compare_exchange(0, signal, Ordering::Relaxed, Ordering::Relaxed);
}

pub fn install() -> io::Result<()> {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = request as *const () as usize;
        unsafe { libc::sigemptyset(&mut action.sa_mask) };
        if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    if std::process::id() == 1 && unsafe { libc::reboot(libc::RB_DISABLE_CAD) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn requested() -> Option<i32> {
    match REQUESTED.load(Ordering::Relaxed) {
        0 => None,
        signal => Some(signal),
    }
}

pub fn await_ready(mut is_ready: impl FnMut() -> bool) -> bool {
    loop {
        if requested().is_some() {
            return false;
        }
        if is_ready() {
            return requested().is_none();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests;
