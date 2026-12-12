use anyhow::Result;
use firemage_errors::ExpectedContext;
use rustix::fs::{Timespec, Timestamps};

pub(super) fn timestamp(value: &[u8]) -> Result<Timestamps> {
    let value = std::str::from_utf8(value)
        .expected(firemage_errors::Kind::Upstream, "OCI mtime is not UTF-8")?;
    let negative = value.starts_with('-');
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let (seconds, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if !(!seconds.is_empty()
        && seconds.bytes().all(|b| b.is_ascii_digit())
        && fraction.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(firemage_errors::upstream!("invalid OCI mtime"));
    };
    let seconds: i64 = seconds
        .parse()
        .expected(firemage_errors::Kind::Upstream, "OCI mtime exceeds i64")?;
    if !(fraction.len() <= 9) {
        return Err(firemage_errors::upstream!(
            "OCI mtime exceeds nanosecond precision"
        ));
    };
    let nanos: i64 = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<i64>()? * 10_i64.pow(9 - fraction.len() as u32)
    };
    let (tv_sec, tv_nsec) = if negative && nanos != 0 {
        (
            seconds
                .checked_neg()
                .and_then(|n| n.checked_sub(1))
                .expected(firemage_errors::Kind::Upstream, "OCI mtime underflow")?,
            1_000_000_000 - nanos,
        )
    } else if negative {
        (-seconds, 0)
    } else {
        (seconds, nanos)
    };
    let time = Timespec { tv_sec, tv_nsec };
    Ok(Timestamps {
        last_access: time,
        last_modification: time,
    })
}

pub(super) fn xattr_name(key: &[u8]) -> Result<Option<&str>> {
    if key.starts_with(b"LIBARCHIVE.xattr.") {
        return Err(firemage_errors::upstream!(
            "OCI LIBARCHIVE encoded xattrs are not supported"
        ));
    }
    if key.starts_with(b"SCHILY.acl.") {
        return Err(firemage_errors::upstream!(
            "OCI POSIX ACL metadata is not supported"
        ));
    }
    let Some(name) = key.strip_prefix(b"SCHILY.xattr.") else {
        return Ok(None);
    };
    let name = std::str::from_utf8(name).expected(
        firemage_errors::Kind::Upstream,
        "OCI xattr name is not UTF-8",
    )?;
    if !(name.len() <= 255 && !name.contains('\0')) {
        return Err(firemage_errors::upstream!("invalid OCI xattr name"));
    };
    if !((name.starts_with("user.") && name.len() > 5) || name == "security.capability") {
        return Err(firemage_errors::upstream!(
            "unsupported OCI xattr namespace: {name}"
        ));
    };
    Ok(Some(name))
}

pub(super) fn decimal(value: &[u8]) -> Result<u64> {
    if !(!value.is_empty() && value.iter().all(u8::is_ascii_digit)) {
        return Err(firemage_errors::upstream!("invalid OCI numeric PAX value"));
    };
    std::str::from_utf8(value)?.parse().expected(
        firemage_errors::Kind::Upstream,
        "OCI numeric PAX value exceeds u64",
    )
}
