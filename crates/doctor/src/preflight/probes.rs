#![allow(unsafe_code)]
use std::path::{Path, PathBuf};

pub fn is_kvm_available() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}
pub(crate) fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}
pub(crate) fn is_root() -> bool {
    (unsafe { libc::geteuid() }) == 0
}
pub(crate) fn is_writable(path: &Path) -> bool {
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}
/// `path` itself when it exists, otherwise its nearest existing ancestor.
pub(crate) fn nearest_existing(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    path.ancestors()
        .find(|ancestor| ancestor.exists())
        .map(Path::to_path_buf)
}
/// CAP_NET_ADMIN (bit 12) in the effective capability set.
pub(crate) fn is_net_admin() -> bool {
    has_capability(12)
}
/// CAP_NET_RAW (bit 13) in the effective capability set.
pub(crate) fn is_net_raw() -> bool {
    has_capability(13)
}
fn has_capability(bit: u32) -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("CapEff:"))
                .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())
        })
        .is_some_and(|caps| caps & (1 << bit) != 0)
}
/// Installs and removes a temporary netdev table whose regular chain holds a `log group`
/// rule; unlike `nft -c`, this exercises the kernel's logger lookup for the family. The
/// table name carries the pid so concurrent probes never delete each other's table.
pub(crate) fn nft_log_group_probe() -> Result<(), String> {
    use std::io::Write;
    let table = format!("fmprobe{}", std::process::id());
    let script = format!(
        "add table netdev {table}\nadd chain netdev {table} probe\nadd rule netdev {table} probe limit rate 1/second log group 65535\ndelete table netdev {table}\n"
    );
    let mut child = std::process::Command::new("nft")
        .args(["-f", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(script.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        let _ = std::process::Command::new("nft")
            .args(["delete", "table", "netdev", &table])
            .output();
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}
