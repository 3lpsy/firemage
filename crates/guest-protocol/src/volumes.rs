use serde::{Deserialize, Serialize};
use std::io;

/// Seed path of the volume list that `firemage-guest --volumes` mounts.
pub const VOLUMES_FILE: &str = "firemage/volumes.json";
pub const MAX_VOLUMES: usize = 8;
/// Guest trees Firemage or the kernel own; no volume may cover them.
const RESERVED_PATHS: [&str; 5] = ["/firemage", "/proc", "/sys", "/dev", "/run"];

/// A VM-private ext4 volume, found by its filesystem label `name` and mounted at `guest_path`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestVolume {
    pub name: String,
    pub guest_path: String,
}

impl GuestVolume {
    pub fn validate(&self) -> io::Result<()> {
        validate_volume_name(&self.name)?;
        validate_volume_path(&self.guest_path)
    }
}

/// `^[a-z][a-z0-9_]{0,15}$`: fits an ext4 label and a Firecracker drive id; `rootfs` and
/// `firemage*` stay reserved.
pub fn validate_volume_name(name: &str) -> io::Result<()> {
    let bytes = name.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 16
        || !bytes[0].is_ascii_lowercase()
        || !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
        || name == "rootfs"
        || name.starts_with("firemage")
    {
        return Err(invalid(
            "volume names must match [a-z][a-z0-9_]{0,15} and not be rootfs or firemage*",
        ));
    }
    Ok(())
}

/// A normalized absolute path other than `/`, outside the reserved guest trees.
pub fn validate_volume_path(path: &str) -> io::Result<()> {
    let normalized = path.len() <= 4096
        && path.starts_with('/')
        && path.len() > 1
        && !path.chars().any(char::is_control)
        && path[1..]
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..");
    if !normalized
        || RESERVED_PATHS
            .iter()
            .any(|reserved| is_within(path, reserved))
    {
        return Err(invalid(
            "volume guest_path must be a normalized absolute path outside /, /firemage, /proc, /sys, /dev and /run",
        ));
    }
    Ok(())
}

/// At most eight valid volumes with unique names and paths, none inside another.
pub fn validate_volumes(volumes: &[GuestVolume]) -> io::Result<()> {
    if volumes.len() > MAX_VOLUMES {
        return Err(invalid("at most 8 volumes are allowed"));
    }
    for (index, volume) in volumes.iter().enumerate() {
        volume.validate()?;
        for other in &volumes[..index] {
            if other.name == volume.name
                || is_within(&volume.guest_path, &other.guest_path)
                || is_within(&other.guest_path, &volume.guest_path)
            {
                return Err(invalid(
                    "volume names must be unique and volume paths must not nest",
                ));
            }
        }
    }
    Ok(())
}

/// Whether `path` is `base` or below it, comparing non-empty path components.
pub fn is_within(path: &str, base: &str) -> bool {
    let mut path = path.split('/').filter(|part| !part.is_empty());
    base.split('/')
        .filter(|part| !part.is_empty())
        .all(|part| path.next() == Some(part))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
