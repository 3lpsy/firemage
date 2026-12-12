#![allow(unsafe_code)]
use super::superblock;
use firemage_guest_protocol::GuestVolume;
use std::{
    ffi::CString,
    fs,
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const MAX_CONFIG_BYTES: u64 = 64 * 1024;

/// A virtio block device: its node, `major:minor` and ext label.
#[derive(Debug)]
pub(super) struct Device {
    pub path: PathBuf,
    pub number: String,
    pub label: Option<Vec<u8>>,
}

/// Mounts every listed volume by label, `nodev,nosuid`; any failure stops the boot.
pub fn run(config: &Path) -> io::Result<()> {
    firemage_guest_workload::ensure_root()?;
    let mut bytes = Vec::new();
    fs::File::open(config)?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(io::Error::other("volume configuration exceeds limit"));
    }
    let volumes: Vec<GuestVolume> = serde_json::from_slice(&bytes)?;
    firemage_guest_protocol::validate_volumes(&volumes)?;
    let devices = devices()?;
    let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
    for volume in &volumes {
        let device = select(&devices, volume)?;
        fs::create_dir_all(&volume.guest_path)?;
        if is_mounted(&mountinfo, &device.number, &volume.guest_path) {
            continue;
        }
        mount(&device.path, Path::new(&volume.guest_path)).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("volume {}: mount failed: {error}", volume.name),
            )
        })?;
        println!(
            "[firemage] volume {} mounted at {}",
            volume.name, volume.guest_path
        );
        let grown = super::grow::fill_device(&device.path, Path::new(&volume.guest_path)).map_err(
            |error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "volume {}: growing to its disk failed: {error}",
                        volume.name
                    ),
                )
            },
        )?;
        if let Some(blocks) = grown {
            println!("[firemage] volume {} grown to {blocks} blocks", volume.name);
        }
    }
    Ok(())
}

/// The one device labeled with the volume's name.
pub(super) fn select<'a>(devices: &'a [Device], volume: &GuestVolume) -> io::Result<&'a Device> {
    let mut matches = devices
        .iter()
        .filter(|device| device.label.as_deref() == Some(volume.name.as_bytes()));
    match (matches.next(), matches.next()) {
        (Some(device), None) => Ok(device),
        (None, _) => Err(io::Error::other(format!(
            "volume {}: no disk labeled {}",
            volume.name, volume.name
        ))),
        (Some(_), Some(_)) => Err(io::Error::other(format!(
            "volume {}: more than one disk labeled {}",
            volume.name, volume.name
        ))),
    }
}

/// Whether `/proc/self/mountinfo` already shows device `number` mounted at `path`.
pub(super) fn is_mounted(mountinfo: &str, number: &str, path: &str) -> bool {
    mountinfo.lines().any(|line| {
        let mut fields = line.split(' ');
        let device = fields.nth(2);
        let target = fields.nth(1).map(unescape);
        device == Some(number) && target.as_deref() == Some(path)
    })
}

// mountinfo escapes space, tab, newline and backslash as three-digit octal.
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let octal = bytes.get(index + 1..index + 4).filter(|digits| {
            bytes[index] == b'\\' && digits.iter().all(|digit| (b'0'..=b'7').contains(digit))
        });
        if let Some(digits) = octal {
            output.push(digits.iter().fold(0u8, |value, digit| {
                value.wrapping_mul(8).wrapping_add(digit - b'0')
            }));
            index += 4;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn devices() -> io::Result<Vec<Device>> {
    let mut devices = Vec::new();
    for entry in fs::read_dir("/sys/block")? {
        let name = entry?.file_name();
        if !name.as_bytes().starts_with(b"vd") {
            continue;
        }
        let number = fs::read_to_string(Path::new("/sys/block").join(&name).join("dev"))?;
        let path = Path::new("/dev").join(&name);
        let label = superblock::read_label(&path)?;
        devices.push(Device {
            path,
            number: number.trim().to_owned(),
            label,
        });
    }
    Ok(devices)
}

fn mount(device: &Path, target: &Path) -> io::Result<()> {
    let source = CString::new(device.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    let kind = CString::new("ext4")?;
    let result = unsafe {
        libc::mount(
            source.as_ptr(),
            target.as_ptr(),
            kind.as_ptr(),
            libc::MS_NODEV | libc::MS_NOSUID,
            std::ptr::null(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
