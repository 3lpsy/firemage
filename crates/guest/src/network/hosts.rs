use super::config::read_bounded;
use std::{
    fs::OpenOptions,
    io::{self, Write},
    net::IpAddr,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const MARKER: &[u8] = b"# firemage gateway";
const NAME: &[u8] = b"gateway.firemage.internal";

pub(super) fn render(previous: &[u8], gateway: IpAddr) -> Vec<u8> {
    let mut result = Vec::with_capacity(previous.len() + 96);
    for line in previous.split_inclusive(|byte| *byte == b'\n') {
        let owned = line
            .trim_ascii_end()
            .strip_suffix(MARKER)
            .is_some_and(|prefix| {
                prefix
                    .split(|byte| byte.is_ascii_whitespace())
                    .any(|word| word == NAME)
            });
        if !owned {
            result.extend_from_slice(line);
        }
    }
    if !result.is_empty() && !result.ends_with(b"\n") {
        result.push(b'\n');
    }
    result.extend_from_slice(
        format!("{gateway}\tgateway.firemage.internal # firemage gateway\n").as_bytes(),
    );
    result
}

pub(super) fn read(path: &Path, gateway: IpAddr) -> io::Result<Vec<u8>> {
    match read_bounded(path, 1024 * 1024) {
        Ok(previous) => Ok(render(&previous, gateway)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(render(&[], gateway)),
        Err(error) => Err(error),
    }
}

pub(super) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("guest hosts path must be a regular file"));
    }
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    file.sync_all()
}
