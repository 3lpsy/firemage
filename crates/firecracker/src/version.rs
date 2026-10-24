/// The Firecracker `(major, minor)` release Firemage is tested with; CI pins a patch of it.
pub const TESTED_MINOR: (u64, u64) = (1, 17);

/// `(major, minor)` of a release such as `1.17.0` or `v1.17.1-dev`; `None` when unparsable.
pub fn minor_release(version: &str) -> Option<(u64, u64)> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    parts.next()?;
    Some((major, minor))
}
