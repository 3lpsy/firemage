#![allow(unsafe_code)]
use crate::progress::Channel;
use serde_json::{Value, json};
use std::{
    io,
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::Duration,
};

pub struct Reporter {
    stop: mpsc::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Reporter {
    pub fn start(channel: Arc<Channel>, attachment: Option<usize>) -> io::Result<Self> {
        firemage_mount_fs::benchmark_timing::enable()?;
        let role = if attachment.is_some() {
            "endpoint"
        } else {
            "coordinator"
        };
        let identity = crate::process::identity(std::process::id(), role)
            .ok_or_else(|| io::Error::other("timing process identity unavailable"))?;
        let instance = uuid::Uuid::new_v4().to_string();
        monotonic_ns()?;
        let (stop, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new().spawn(move || {
            let mut sequence = 0;
            let mut dropped = 0;
            let mut observe = || -> io::Result<()> {
                sequence += 1;
                let record = observation(&identity, attachment, &instance, sequence, dropped)?;
                let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
                if !channel.send(&bytes)? {
                    dropped += 1;
                }
                Ok(())
            };
            loop {
                if observe().is_err() {
                    return;
                }
                if !matches!(
                    receiver.recv_timeout(Duration::from_secs(1)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    let _ = observe();
                    return;
                }
            }
        })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn observation(
    identity: &Value,
    attachment: Option<usize>,
    instance: &str,
    sequence: u64,
    dropped: u64,
) -> io::Result<Value> {
    // Taking the timestamp first lets the driver prove the snapshot follows its reply receipt.
    let snapshot_start_ns = monotonic_ns()?;
    let (snapshot, error) = match firemage_mount_fs::benchmark_timing::snapshot() {
        Ok(Some(snapshot)) => (Some(snapshot), None),
        Ok(None) => (None, Some("batch timing is disabled".to_owned())),
        Err(error) => (
            None,
            Some(error.to_string().chars().take(512).collect::<String>()),
        ),
    };
    Ok(json!({
        "schema": 1, "type": "batch-timing", "role": identity["role"], "pid": identity["pid"],
        "proc_starttime": identity["proc_starttime"], "instance": instance, "attachment": attachment,
        "sequence": sequence, "snapshot_start_ns": snapshot_start_ns, "dropped": dropped,
        "snapshot": snapshot, "error": error,
    }))
}

fn monotonic_ns() -> io::Result<u64> {
    let mut value = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut value) } != 0 {
        return Err(io::Error::last_os_error());
    }
    u64::try_from(value.tv_sec)
        .ok()
        .and_then(|seconds| seconds.checked_mul(1_000_000_000))
        .and_then(|seconds| {
            u64::try_from(value.tv_nsec)
                .ok()
                .and_then(|nanos| seconds.checked_add(nanos))
        })
        .ok_or_else(|| io::Error::other("invalid monotonic timing clock"))
}
