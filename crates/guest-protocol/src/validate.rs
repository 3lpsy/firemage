use crate::messages::{SESSION_VERSION, VERSION};
use std::io;

pub const MAX_USER_BYTES: usize = 32;
/// Reserved for the main workload; never created through `Attach`.
pub const RESERVED_SESSION: &str = "main";
const MAX_ARGS: usize = 64;
const MAX_ARG_BYTES: usize = 4096;
const MAX_COMMAND_BYTES: usize = 16_384;
const MAX_CWD_BYTES: usize = 4096;

pub fn validate_size(rows: u16, cols: u16) -> io::Result<()> {
    if !(1..=1000).contains(&rows) || !(1..=1000).contains(&cols) {
        return Err(invalid("terminal dimensions must be between 1 and 1000"));
    }
    Ok(())
}

/// A non-empty argv within the shared bounds: 64 args, 4 KiB each, 16 KiB total, no NUL.
pub fn validate_command(command: &[String]) -> io::Result<()> {
    if command.is_empty() || !is_within_bounds(command) {
        return Err(invalid("invalid shell command"));
    }
    Ok(())
}

/// `Open` keeps accepting an empty argv (the helper's `/bin/sh -i` default) for older hosts.
pub fn validate_open(version: u32, command: &[String], rows: u16, cols: u16) -> io::Result<()> {
    if version != VERSION {
        return Err(invalid("unsupported guest protocol version"));
    }
    validate_size(rows, cols)?;
    if !is_within_bounds(command) {
        return Err(invalid("invalid shell command"));
    }
    Ok(())
}

pub fn validate_attach(
    version: u32,
    command: &[String],
    user: Option<&str>,
    rows: u16,
    cols: u16,
) -> io::Result<()> {
    if version != SESSION_VERSION {
        return Err(invalid("unsupported guest protocol version"));
    }
    validate_size(rows, cols)?;
    validate_command(command)?;
    user.map_or(Ok(()), validate_user)
}

/// An absolute guest directory of at most 4 KiB without NUL; the guest checks it exists.
pub fn validate_cwd(cwd: &str) -> io::Result<()> {
    if !cwd.starts_with('/') || cwd.len() > MAX_CWD_BYTES || cwd.contains('\0') {
        return Err(invalid(
            "working directory must be an absolute guest path of at most 4096 bytes",
        ));
    }
    Ok(())
}

/// `^[a-z0-9][a-z0-9._-]{0,31}$`; callers refuse `RESERVED_SESSION` where it applies.
pub fn validate_session_name(name: &str) -> io::Result<()> {
    let bytes = name.as_bytes();
    let is_valid = (1..=32).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(byte)
        });
    if !is_valid {
        return Err(invalid(
            "session names are 1-32 characters of a-z, 0-9, '.', '_' or '-', starting with a letter or digit",
        ));
    }
    Ok(())
}

/// `List` and `Kill` exist only from `SESSION_VERSION` on.
pub fn validate_session_version(version: u32) -> io::Result<()> {
    if version != SESSION_VERSION {
        return Err(invalid("unsupported guest protocol version"));
    }
    Ok(())
}

/// A passwd-style name (`[a-z_][a-z0-9_-]{0,30}` with an optional trailing `$`) or a decimal uid.
pub fn validate_user(user: &str) -> io::Result<()> {
    let bytes = user.as_bytes();
    let is_uid = !bytes.is_empty()
        && bytes.iter().all(u8::is_ascii_digit)
        && user.parse::<u32>().is_ok_and(|uid| uid < u32::MAX);
    let name = user.strip_suffix('$').unwrap_or(user).as_bytes();
    let is_name = name
        .first()
        .is_some_and(|first| first.is_ascii_lowercase() || *first == b'_')
        && name.len() < MAX_USER_BYTES
        && name
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(byte));
    if user.len() > MAX_USER_BYTES || !(is_uid || is_name) {
        return Err(invalid("invalid guest user"));
    }
    Ok(())
}

fn is_within_bounds(command: &[String]) -> bool {
    command.len() <= MAX_ARGS
        && command.iter().map(String::len).sum::<usize>() <= MAX_COMMAND_BYTES
        && command
            .iter()
            .all(|arg| arg.len() <= MAX_ARG_BYTES && !arg.contains('\0'))
        && command.first().is_none_or(|program| !program.is_empty())
}

pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
