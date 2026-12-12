#![allow(unsafe_code)]
use crate::{
    MAX_DEPTH,
    directory::{Directory, cstring},
};
use anyhow::{Context, ensure};

pub(crate) fn ensure_metadata_path(path: &[u8], is_symlink: bool) -> anyhow::Result<()> {
    let parts: Vec<_> = path.split(|byte| *byte == b'/').collect();
    for (index, part) in parts.iter().enumerate() {
        if *part == b".git" {
            ensure!(!is_symlink, "Git administrative paths cannot be symlinks");
            let rest = &parts[index + 1..];
            ensure!(
                rest.first().is_none_or(|part| *part != b"hooks"),
                "Git hooks cannot be installed from an asset"
            );
            ensure!(
                rest != [
                    b"objects".as_slice(),
                    b"info".as_slice(),
                    b"alternates".as_slice()
                ],
                "Git alternate object paths cannot be installed"
            );
            ensure!(
                rest != [b"commondir".as_slice()],
                "Git shared metadata paths cannot be installed"
            );
        }
    }
    Ok(())
}

pub(crate) fn ensure_link(path: &[u8], target: &[u8]) -> anyhow::Result<()> {
    ensure!(
        !target.is_empty()
            && target.len() <= 4096
            && !target.starts_with(b"/")
            && !target.iter().any(|byte| *byte < 32 || *byte == 127),
        "invalid asset symlink target"
    );
    let mut depth = path.split(|byte| *byte == b'/').count() - 1;
    for part in target.split(|byte| *byte == b'/') {
        match part {
            b"" | b"." => {}
            b".." => {
                depth = depth
                    .checked_sub(1)
                    .context("asset symlink escapes checkout")?
            }
            _ => depth += 1,
        }
        ensure!(depth <= MAX_DEPTH, "asset symlink exceeds depth limit");
    }
    Ok(())
}

pub(crate) fn ensure_resolves_beneath(root: &Directory, path: &[u8]) -> anyhow::Result<()> {
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let path = cstring(path)?;
    // Follow ordinary symlinks only after the full checkout exists, confined to that checkout.
    let how = OpenHow {
        flags: (libc::O_PATH | libc::O_CLOEXEC) as u64,
        mode: 0,
        resolve: 0x0b,
    };
    let result = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.fd(),
            path.as_ptr(),
            &how,
            std::mem::size_of::<OpenHow>(),
        )
    };
    if result < 0 {
        return Err(std::io::Error::last_os_error())
            .context("asset symlink is dangling or escapes checkout");
    }
    unsafe {
        libc::close(result as i32);
    }
    Ok(())
}
