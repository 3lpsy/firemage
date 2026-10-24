use super::config::read_bounded;
use std::{io, path::Path};

const CONTROLS: &[&str] = &[
    "accept_ra",
    "autoconf",
    "accept_redirects",
    "use_tempaddr",
    "accept_dad",
];

pub(super) fn ensure_ipv6(root: &Path) -> io::Result<()> {
    for interface in ["all", "eth0"] {
        let path = root.join(interface).join("disable_ipv6");
        let value = read_bounded(&path, 32).map_err(|error| {
            io::Error::other(format!(
                "IPv6 requires guest kernel support on eth0: {error}"
            ))
        })?;
        if value.trim_ascii() != b"0" {
            return Err(io::Error::other(
                "IPv6 is disabled in the guest; enable IPv6 for eth0",
            ));
        }
    }
    Ok(())
}

pub(super) fn configure(root: &Path) -> io::Result<()> {
    for name in CONTROLS {
        let path = root.join("eth0").join(name);
        std::fs::write(&path, b"0\n")
            .map_err(|error| io::Error::other(format!("configure eth0 IPv6 {name}: {error}")))?;
    }
    Ok(())
}
