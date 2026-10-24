use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
};

const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug)]
pub(super) struct Record {
    pub(super) device: (u32, u32),
    pub(super) root: Vec<u8>,
    pub(super) point: Vec<u8>,
    pub(super) read_only: bool,
    pub(super) flags: libc::c_ulong,
}

pub(super) struct Snapshot {
    pub(super) records: BTreeMap<u64, Record>,
    bytes: Vec<u8>,
}

impl Snapshot {
    pub(super) fn read() -> io::Result<Self> {
        Self::parse(read_bytes()?)
    }

    pub(super) fn parse(bytes: Vec<u8>) -> io::Result<Self> {
        let mut records = BTreeMap::new();
        for line in bytes
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
        {
            let fields: Vec<_> = line.split(|byte| *byte == b' ').collect();
            let separator = fields
                .iter()
                .position(|field| *field == b"-")
                .ok_or_else(invalid)?;
            if fields.len() < 10
                || separator < 6
                || fields.len() != separator + 4
                || fields.iter().any(|field| field.is_empty())
            {
                return Err(invalid());
            }
            let id = number(fields[0])?;
            let _: u64 = number(fields[1])?;
            let device = fields[2].split(|byte| *byte == b':').collect::<Vec<_>>();
            if device.len() != 2 {
                return Err(invalid());
            }
            let record = Record {
                device: (number(device[0])?, number(device[1])?),
                root: unescape(fields[3])?,
                point: unescape(fields[4])?,
                read_only: fields[5]
                    .split(|byte| *byte == b',')
                    .any(|flag| flag == b"ro"),
                flags: mount_flags(fields[5]),
            };
            if !record.root.starts_with(b"/")
                || !record.point.starts_with(b"/")
                || records.insert(id, record).is_some()
                || records.len() > 65536
            {
                return Err(invalid());
            }
        }
        if records.is_empty() || bytes.len() as u64 > MAX_BYTES {
            return Err(invalid());
        }
        Ok(Self { records, bytes })
    }

    pub(super) fn ensure_unchanged(&self) -> io::Result<()> {
        if read_bytes()? != self.bytes {
            return Err(io::Error::other(
                "guest mount topology changed during attachment preparation",
            ));
        }
        Ok(())
    }
}

fn mount_flags(options: &[u8]) -> libc::c_ulong {
    options
        .split(|byte| *byte == b',')
        .fold(0, |flags, option| {
            flags
                | match option {
                    b"nosuid" => libc::MS_NOSUID,
                    b"nodev" => libc::MS_NODEV,
                    b"noexec" => libc::MS_NOEXEC,
                    b"noatime" => libc::MS_NOATIME,
                    b"nodiratime" => libc::MS_NODIRATIME,
                    b"relatime" => libc::MS_RELATIME,
                    b"strictatime" => libc::MS_STRICTATIME,
                    _ => 0,
                }
        })
}

fn read_bytes() -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open("/proc/self/mountinfo")?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid());
    }
    Ok(bytes)
}

fn number<T: std::str::FromStr>(bytes: &[u8]) -> io::Result<T> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(invalid());
    }
    std::str::from_utf8(bytes)
        .map_err(|_| invalid())?
        .parse()
        .map_err(|_| invalid())
}

fn unescape(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut decoded = Vec::new();
    let mut position = 0;
    while position < bytes.len() {
        if bytes[position] != b'\\' {
            decoded.push(bytes[position]);
            position += 1;
            continue;
        }
        let escape = bytes.get(position + 1..position + 4).ok_or_else(invalid)?;
        decoded.push(match escape {
            b"040" => b' ',
            b"011" => b'\t',
            b"012" => b'\n',
            b"134" => b'\\',
            _ => return Err(invalid()),
        });
        position += 4;
    }
    Ok(decoded)
}

fn invalid() -> io::Error {
    io::Error::other("invalid or oversized guest mount topology")
}

#[cfg(test)]
#[path = "tests/mountinfo_tests.rs"]
mod tests;
