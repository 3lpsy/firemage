//! Case `firecracker`: the pinned VMM boots the pinned kernel and root filesystem through its own
//! Unix API, with no Firemage involved, so a host or fixture fault is told apart from a product one.

use super::run::ensure;
use firemage_test_host::{guest::BOOT_ARGS, host::Host, lane::Outcome, process, wait};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

pub fn run(host: &Host) -> Outcome {
    let directory = host.root.join("firecracker-boot");
    let result = boot(host, &directory);
    if let Err(error) = &result {
        eprintln!("firecracker failed: {error:#}");
        if let Ok(serial) = std::fs::read(directory.join("serial.log")) {
            eprintln!("--- serial ---\n{}", process::tail(&serial));
        }
    }
    Outcome {
        is_passed: result.is_ok(),
        is_cleaned: !directory.exists() || std::fs::remove_dir_all(&directory).is_ok(),
    }
}

fn boot(host: &Host, directory: &Path) -> anyhow::Result<()> {
    std::fs::create_dir(directory)?;
    let rootfs = directory.join("rootfs.ext4");
    std::fs::copy(&host.rootfs, &rootfs)?;
    let seed = directory.join("seed");
    std::fs::create_dir(&seed)?;
    std::fs::write(
        seed.join("run.sh"),
        "echo FIREMAGE_BOOT_OK\necho boot-ok > /firemage/output/result\n",
    )?;
    let seed_disk = directory.join("seed.ext4");
    std::fs::File::create(&seed_disk)?.set_len(16 * 1024 * 1024)?;
    let mut mkfs = Command::new("mkfs.ext4");
    mkfs.args(["-q", "-F", "-d"]).arg(&seed).arg(&seed_disk);
    process::checked(&mut mkfs, Duration::from_secs(60))?;
    let socket = directory.join("firecracker.sock");
    let log = std::fs::File::create(directory.join("serial.log"))?;
    let mut vmm = Command::new(&host.vmm.firecracker)
        .arg("--api-sock")
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    let result = configure(host, &socket, &rootfs, &seed_disk)
        .and_then(|()| process::wait(&mut vmm, Duration::from_secs(60)));
    if vmm.try_wait()?.is_none() {
        let _ = vmm.kill();
        let _ = vmm.wait();
    }
    let status = result?;
    ensure(status.success(), || format!("the VMM exited {status}"))?;
    let serial = std::fs::read_to_string(directory.join("serial.log"))?;
    ensure(serial.contains("FIREMAGE_BOOT_OK"), || {
        "the guest never ran its seed script".into()
    })?;
    for (file, expected) in [("result", "boot-ok\n"), ("exit-code", "0\n")] {
        let mut debugfs = Command::new("debugfs");
        debugfs
            .arg("-R")
            .arg(format!("cat /firemage/output/{file}"))
            .arg(&rootfs);
        let output = process::checked(&mut debugfs, Duration::from_secs(30))?;
        ensure(output.stdout == expected.as_bytes(), || {
            format!(
                "output {file}: {:?}",
                String::from_utf8_lossy(&output.stdout)
            )
        })?;
    }
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

fn configure(host: &Host, socket: &Path, rootfs: &Path, seed: &Path) -> anyhow::Result<()> {
    wait::condition(
        "the Firecracker API socket",
        Duration::from_secs(10),
        || Ok(UnixStream::connect(socket).is_ok()),
    )?;
    let drive = |id: &str, path: &Path, is_root: bool| json!({"drive_id": id, "path_on_host": path, "is_root_device": is_root, "is_read_only": !is_root});
    for (path, body) in [
        (
            "/machine-config",
            json!({"vcpu_count": 1, "mem_size_mib": 256}),
        ),
        (
            "/boot-source",
            json!({"kernel_image_path": host.kernel, "boot_args": BOOT_ARGS}),
        ),
        ("/drives/rootfs", drive("rootfs", rootfs, true)),
        ("/drives/seed", drive("seed", seed, false)),
        ("/actions", json!({"action_type": "InstanceStart"})),
    ] {
        let (status, reply) = vmm_request(socket, "PUT", path, Some(&body))?;
        ensure(status == 204, || format!("PUT {path}: {status} {reply}"))?;
    }
    Ok(())
}

/// One HTTP/1.1 exchange with a Firecracker API socket; returns the status and body.
pub fn vmm_request(
    socket: &Path,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> anyhow::Result<(u16, String)> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let body = body.map(Value::to_string).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: application/json\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    // Firecracker may keep the connection open, so read exactly the head and Content-Length.
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        anyhow::ensure!(
            head.len() < 64 * 1024,
            "oversized Firecracker response head"
        );
        if stream.read(&mut byte)? == 0 {
            break;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; length.min(1024 * 1024)];
    stream.read_exact(&mut body)?;
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}
