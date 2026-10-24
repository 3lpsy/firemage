use anyhow::{Context, Result, ensure};
use firemage_hardware_usbip::{DeviceKey, UsbHost};
use firemage_hardware_worker::{RawUsbObserver, RawUsbPhase, RawUsbWorkerConfig, spawn_raw_usb};
use firemage_usbip_protocol::LayoutObservation;
use std::{
    future::Future,
    io::Write,
    os::fd::{FromRawFd, OwnedFd},
    path::Path,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[path = "usbip/synthetic.rs"]
mod synthetic;

struct Observer {
    host: Arc<UsbHost>,
    key: DeviceKey,
    confirmations: Arc<AtomicU64>,
}

impl RawUsbObserver for Observer {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<LayoutObservation>> + Send + '_>> {
        Box::pin(async move {
            let host = self.host.clone();
            let key = self.key.clone();
            let observed = tokio::task::spawn_blocking(move || host.observe_layout(&key)).await??;
            self.confirmations.fetch_add(1, Ordering::Relaxed);
            Ok(observed)
        })
    }
}

// This probe supplies a fixture-owned device to the production validator and confined worker.
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--internal-hardware-worker") {
        return firemage_hardware_worker::run_inherited();
    }
    if args.get(1).map(String::as_str) == Some("--synthetic") {
        return synthetic::run(&args);
    }
    ensure!(
        args.len() == 6,
        "usage: firemage-test-usbip KERNEL_FD GUEST_FD UID GID BUS_ID"
    );
    let kernel_fd: i32 = args[1].parse()?;
    let guest_fd: i32 = args[2].parse()?;
    ensure!(
        kernel_fd >= 3 && guest_fd >= 3 && kernel_fd != guest_fd,
        "invalid descriptors"
    );
    let kernel = unsafe { OwnedFd::from_raw_fd(kernel_fd) };
    let guest = unsafe { OwnedFd::from_raw_fd(guest_fd) };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run(&args, kernel, guest))
}

async fn run(args: &[String], kernel: OwnedFd, guest: OwnedFd) -> Result<()> {
    let host = Arc::new(UsbHost::open()?);
    let device = host
        .inventory()?
        .devices
        .into_iter()
        .find(|device| device.key.bus_id == args[5])
        .context("fixture USB observation unavailable")?;
    ensure!(
        device
            .serial
            .as_ref()
            .is_some_and(|serial| serial.starts_with("fm-proof-")),
        "not a test-owned USB gadget"
    );
    let path = Path::new("/sys/bus/usb/devices")
        .join(&device.key.bus_id)
        .canonicalize()?;
    ensure!(
        path.starts_with("/sys/devices/platform")
            && path
                .components()
                .any(|part| part.as_os_str().to_str().is_some_and(|name| name
                    .strip_prefix("dummy_hcd.")
                    .is_some_and(|number| !number.is_empty()
                        && number.bytes().all(|byte| byte.is_ascii_digit())))),
        "USB proof requires the emulated host controller"
    );
    let observed = host.observe_layout(&device.key)?;
    let confirmations = Arc::new(AtomicU64::new(0));
    let observer = Arc::new(Observer {
        host,
        key: device.key.clone(),
        confirmations: confirmations.clone(),
    });
    supervise(
        RawUsbWorkerConfig {
            uid: args[3].parse()?,
            gid: args[4].parse()?,
            generation: 1,
            cgroup_procs: None,
            devid: device.key.devid(),
            descriptors: device.descriptors,
            observed,
        },
        kernel,
        guest,
        observer,
        confirmations,
    )
    .await
}

async fn supervise(
    config: RawUsbWorkerConfig,
    kernel: OwnedFd,
    guest: OwnedFd,
    observer: Arc<dyn RawUsbObserver>,
    confirmations: Arc<AtomicU64>,
) -> Result<()> {
    let worker = spawn_raw_usb(config, kernel, guest, observer, CancellationToken::new()).await?;
    // The test supervisor creates exactly one child; keep crash injection out of the production API.
    // The worker's parent is the shared spawner thread, so collect children from every task.
    let mut children = Vec::new();
    for task in std::fs::read_dir("/proc/self/task")? {
        if let Ok(list) = std::fs::read_to_string(task?.path().join("children")) {
            for child in list.split_whitespace() {
                children.push(child.parse::<u32>()?);
            }
        }
    }
    ensure!(
        children.len() == 1,
        "USB proof supervisor has unexpected children: {children:?}"
    );
    println!(
        "{}",
        serde_json::json!({"ready": true, "pid": children[0], "production_validator": true})
    );
    std::io::stdout().flush()?;
    while worker.is_running() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    worker.shutdown().await;
    let status = worker.status();
    eprintln!(
        "USBIP_WORKER_STATUS {}",
        serde_json::json!({"status": status,
        "layout_confirmations": confirmations.load(Ordering::Relaxed)})
    );
    ensure!(
        status.phase != RawUsbPhase::Failed,
        "USB/IP worker failed: {}",
        status.reason.unwrap_or_default()
    );
    Ok(())
}
