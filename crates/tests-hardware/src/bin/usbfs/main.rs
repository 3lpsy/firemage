#![allow(unsafe_code)]
use anyhow::{Result, ensure};
use firemage_hardware_worker::{RawUsbPhase, UsbfsWorkerConfig, spawn_usbfs};
use std::{
    io::Write,
    os::fd::{FromRawFd, OwnedFd},
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

mod observer;

// Only this disposable proof executable accepts an emulated parent observer.
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--internal-usbfs-adapter") {
        return firemage_hardware_worker::run_inherited_usbfs();
    }
    ensure!(
        args.len() == 6,
        "usage: firemage-test-usbfs DEVICE_FD WIRE_FD OBSERVER_FD UID GID"
    );
    let raw: [i32; 3] = [args[1].parse()?, args[2].parse()?, args[3].parse()?];
    ensure!(
        raw.iter().all(|fd| *fd >= 3) && raw[0] != raw[1] && raw[0] != raw[2] && raw[1] != raw[2],
        "invalid USBFS proof descriptors"
    );
    let [device, wire, control] = raw.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
    let control = std::os::unix::net::UnixStream::from(control);
    control.peer_addr()?;
    control.set_nonblocking(true)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let observer = Arc::new(observer::Observer::new(tokio::net::UnixStream::from_std(
                control,
            )?));
            let initial = observer.initial().await?;
            let worker = spawn_usbfs(
                UsbfsWorkerConfig {
                    uid: args[4].parse()?,
                    gid: args[5].parse()?,
                    generation: 1,
                    initial,
                    cgroup_procs: None,
                },
                device,
                wire,
                observer,
                CancellationToken::new(),
            )
            .await?;
            println!(
                "{}",
                serde_json::json!({"ready":true,"pid":worker.id(),"usbfs_adapter":true})
            );
            std::io::stdout().flush()?;
            while worker.is_running() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let status = worker.status();
            worker.shutdown().await?;
            eprintln!(
                "USBFS_ADAPTER_STATUS {}",
                serde_json::json!({
            "success": status.phase == RawUsbPhase::Closed, "reason":status.reason})
            );
            ensure!(
                status.phase == RawUsbPhase::Closed,
                "USBFS adapter failed: {:?}",
                status.reason
            );
            Ok(())
        })
}
