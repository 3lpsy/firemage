#![allow(unsafe_code)]
use super::manifest::inventory;
use crate::control::{as_session, clean, ensure_running, is_root, own_session, stop_group};
use crate::error::{Failure, Outcome};
use crate::jsonio::digest;
use crate::session::readable;
use serde_json::{Map, Value, json};
use std::ffi::CStr;
use std::fs;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

pub const GARAGE_SHA: &str = "f98d317942bb341151a2775162016bb50cf86b865d0108de03eb5db16e2120cd";
const PROBE_USAGE: &[u8] = b"mount benchmark: usage: firemage-mount-bench --session CONFIG\n";

/// Runs every bundled binary's `--help` as the session identity, bounded to 10 s and 64 KiB.
pub fn executable_preflight(bundle: &Path, manifest: &Value) -> Outcome<Value> {
    let mut records = Map::new();
    for name in inventory(manifest) {
        let name = name.as_str();
        ensure_running()?;
        let (mut reader, writer) = std::io::pipe()?;
        let mut command = clean(bundle.join(name));
        command
            .arg("--help")
            .current_dir(bundle)
            .stdin(Stdio::null())
            .stdout(writer.try_clone()?)
            .stderr(writer);
        own_session(&mut command);
        if is_root() {
            as_session(&mut command);
        }
        let mut child = command.spawn()?;
        // The parent's write ends must close, or the merged output never reaches end of file.
        drop(command);
        let checked = (|| -> Outcome<(i32, Vec<u8>)> {
            let deadline = Instant::now() + Duration::from_secs(10);
            let (mut output, mut block) = (Vec::new(), vec![0u8; 65536]);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(Failure::timeout(format!(
                        "benchmark executable preflight timed out: {name}"
                    )));
                }
                if !readable(reader.as_raw_fd(), left)? {
                    continue;
                }
                let read = reader.read(&mut block)?;
                if read == 0 {
                    break;
                }
                if output.len() + read > 65536 {
                    return Err(Failure::failed(format!(
                        "benchmark executable help exceeded 64 KiB: {name}"
                    )));
                }
                output.extend_from_slice(&block[..read]);
            }
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok((status.code().unwrap_or(-1), output));
                }
                if Instant::now() >= deadline {
                    return Err(Failure::timeout(format!(
                        "benchmark executable preflight timed out: {name}"
                    )));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })();
        let stopped = stop_group(&mut child, Duration::from_secs(10));
        let (code, output) = checked?;
        stopped?;
        let probe = name.starts_with("firemage-mount-bench");
        if code != i32::from(probe) || (probe && output != PROBE_USAGE) {
            let shown: String = String::from_utf8_lossy(&output)
                .chars()
                .take(4096)
                .collect();
            return Err(Failure::failed(format!(
                "benchmark executable preflight failed: {name}, exit {code}: {shown}"
            )));
        }
        records.insert(
            name.into(),
            json!({"exit_code": code, "output_bytes": output.len()}),
        );
    }
    Ok(Value::Object(records))
}

fn which(name: &str) -> Option<PathBuf> {
    [
        "/usr/local/sbin",
        "/usr/local/bin",
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/bin",
    ]
    .iter()
    .map(|directory| Path::new(directory).join(name))
    .find(|path| fs::metadata(path).is_ok_and(|meta| meta.is_file()))
}

fn interfaces() -> Vec<String> {
    let mut names = Vec::new();
    // SAFETY: the list is read until its terminator and freed exactly once.
    unsafe {
        let list = libc::if_nameindex();
        if list.is_null() {
            return names;
        }
        let mut entry = list;
        while (*entry).if_index != 0 {
            names.push(
                CStr::from_ptr((*entry).if_name)
                    .to_string_lossy()
                    .into_owned(),
            );
            entry = entry.add(1);
        }
        libc::if_freenameindex(list);
    }
    names.sort();
    names
}

fn free_bytes(path: &Path) -> Outcome<u64> {
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(std::io::Error::other)?;
    // SAFETY: a valid C path and a zeroed statvfs buffer.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(name.as_ptr(), &mut stat) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(stat.f_bavail * stat.f_frsize)
}

/// Pre-staged tools, loopback-only networking, 16 GiB of scratch and pinned fixtures; never substituted.
pub fn prerequisites(
    fixtures: &Path,
    scratch: &Path,
    guest_host: Option<&Path>,
    objects: bool,
) -> Outcome<Value> {
    if !is_root() {
        return Err(Failure::failed(
            "benchmark child requires root in its private namespace",
        ));
    }
    if interfaces() != ["lo"] {
        return Err(Failure::failed(
            "benchmark namespace contains a non-loopback network interface",
        ));
    }
    for tool in [
        "bwrap",
        "unshare",
        "ip",
        "mount",
        "openssl",
        "debugfs",
        "e2fsck",
        "resize2fs",
    ] {
        which(tool)
            .ok_or_else(|| Failure::failed(format!("missing required pre-staged tool: {tool}")))?;
    }
    let free = free_bytes(scratch)?;
    if free < 16 << 30 {
        return Err(Failure::failed(
            "full corpus requires 16 GiB free scratch space; it will not be reduced",
        ));
    }
    let mut records = Map::new();
    if let Some(description) = guest_host {
        // SAFETY: access only reads the path's permission bits.
        let kvm = unsafe { libc::access(c"/dev/kvm".as_ptr(), libc::R_OK | libc::W_OK) } == 0;
        if !kvm {
            return Err(Failure::failed(
                "required real-guest benchmark needs accessible nested KVM",
            ));
        }
        records.extend(prepared_files(description)?);
    }
    let mut names: Vec<&str> = Vec::new();
    if objects {
        names.push("garage");
    }
    for name in names {
        let path = Some(fixtures.join(name));
        let path = path
            .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()))
            .ok_or_else(|| {
                Failure::failed(format!("missing regular pre-staged fixture: {name}"))
            })?;
        let sha = digest(&path)?;
        let pinned = (name == "garage").then_some(GARAGE_SHA);
        if pinned.is_some_and(|pinned| pinned != sha) {
            return Err(Failure::failed(format!(
                "pinned fixture checksum mismatch: {name}"
            )));
        }
        records.insert(name.into(), json!({"path": fs::canonicalize(&path)?.to_string_lossy(), "sha256": sha, "size": fs::metadata(&path)?.len()}));
    }
    let bounded = |path: &str, limit: usize| {
        fs::read_to_string(path)
            .unwrap_or_default()
            .chars()
            .take(limit)
            .collect::<String>()
    };
    Ok(
        json!({"fixtures": records, "free_disk_bytes": free, "kernel": bounded("/proc/sys/kernel/osrelease", 256).trim(),
        "cpu": bounded("/proc/cpuinfo", 32768), "memory": bounded("/proc/meminfo", usize::MAX),
        "mounts": bounded("/proc/self/mountinfo", 65536),
        "cache_condition": "new case files and empty journals; physical cache uncontrolled", "physical_host_pressure": null}),
    )
}

/// The prepared guest host's pinned VMM, kernel and root filesystem, with their digests.
fn prepared_files(description: &Path) -> Outcome<Map<String, Value>> {
    let host: Value = serde_json::from_slice(&fs::read(description)?)?;
    let mut records = Map::new();
    for (name, key) in [
        ("kernel", "kernel"),
        ("rootfs.ext4", "rootfs"),
        ("firecracker", "firecracker"),
        ("jailer", "jailer"),
    ] {
        let path = host[key]
            .as_str()
            .map(PathBuf::from)
            .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()))
            .ok_or_else(|| {
                Failure::failed(format!("missing regular prepared guest file: {name}"))
            })?;
        records.insert(name.into(), json!({"path": path.to_string_lossy(), "sha256": digest(&path)?, "size": fs::metadata(&path)?.len()}));
    }
    Ok(records)
}
