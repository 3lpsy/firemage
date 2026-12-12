#![allow(unsafe_code)]
use crate::{ImportRequest, ImportResponse};
use firemage_worker_sandbox::{LaunchConfig, WorkerProgram, channel};
use std::{
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::{UnixDatagram, UnixStream},
    },
    sync::{Arc, OnceLock, atomic::AtomicBool},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MAX_MESSAGE: usize = 3 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(30);
static SLOTS: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

#[derive(Clone)]
pub struct Importer {
    uid: u32,
    gid: u32,
}
impl Importer {
    pub fn new(uid: u32, gid: u32) -> anyhow::Result<Self> {
        anyhow::ensure!(
            uid > 0 && gid > 0,
            "configure a non-root credential worker identity"
        );
        Ok(Self { uid, gid })
    }
    pub async fn import(&self, input: &ImportRequest) -> anyhow::Result<ImportResponse> {
        let slots = SLOTS.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)));
        let _permit = slots.clone().try_acquire_owned().map_err(|_| {
            firemage_errors::unavailable!("credential import capacity is busy; retry shortly")
        })?;
        let encoded = Zeroizing::new(serde_json::to_vec(input)?);
        firemage_errors::ensure_valid!(
            encoded.len() <= MAX_MESSAGE,
            "credential import request is too large"
        );
        let canceled = Arc::new(AtomicBool::new(false));
        let _cancellation = crate::exchange::Cancellation(canceled.clone());
        let identity = self.clone();
        let deadline = Instant::now() + DEADLINE;
        let operation = tokio::task::spawn_blocking(move || {
            let _permit = _permit;
            identity.exchange(&encoded, deadline, canceled)
        });
        tokio::time::timeout(DEADLINE, operation)
            .await
            .map_err(|_| anyhow::anyhow!("credential import exceeded 30 seconds"))??
    }
    fn exchange(
        &self,
        encoded: &[u8],
        deadline: Instant,
        canceled: Arc<AtomicBool>,
    ) -> anyhow::Result<ImportResponse> {
        let (parent, worker_control) = UnixDatagram::pair()?;
        let (stream, worker_stream) = UnixStream::pair()?;
        let config = LaunchConfig {
            uid: self.uid,
            gid: self.gid,
            program: WorkerProgram::IdentityImport,
            cgroup_fd: None,
            label: firemage_logging::WorkerLabel {
                kind: "credential-import",
                id: uuid::Uuid::new_v4().to_string(),
            },
        };
        let _worker = firemage_worker_sandbox::launch(&config, &worker_control, None)?;
        let remaining = || {
            deadline
                .checked_duration_since(Instant::now())
                .filter(|value| !value.is_zero())
                .ok_or_else(|| anyhow::anyhow!("credential import exceeded 30 seconds"))
        };
        parent.set_write_timeout(Some(remaining()?))?;
        channel::send(&parent, b"import-v1", Some(worker_stream.as_raw_fd()))?;
        drop(worker_stream);
        let mut stream = crate::exchange::Exchange::new(stream, deadline, canceled);
        stream.write_all(&(encoded.len() as u32).to_be_bytes())?;
        stream.write_all(encoded)?;
        let mut length = [0; 4];
        stream.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length) as usize;
        anyhow::ensure!(
            length <= MAX_MESSAGE,
            "credential worker response exceeds its limit"
        );
        let mut output = Zeroizing::new(vec![0; length]);
        stream.read_exact(&mut output)?;
        let response: Result<ImportResponse, String> = serde_json::from_slice(&output)
            .map_err(|_| anyhow::anyhow!("credential worker returned an invalid response"))?;
        // The worker answers with text only when it refused the submitted material.
        response.map_err(|error| firemage_errors::invalid!("{error}"))
    }
}
pub fn run_inherited() -> anyhow::Result<()> {
    openssl::init();
    let mut warmup = [0u8; 32];
    openssl::rand::rand_bytes(&mut warmup)
        .map_err(|_| anyhow::anyhow!("credential cryptography unavailable"))?;
    let limit = libc::rlimit {
        rlim_cur: 30,
        rlim_max: 30,
    };
    anyhow::ensure!(
        unsafe { libc::setrlimit(libc::RLIMIT_CPU, &limit) } == 0,
        "cannot limit credential import CPU"
    );
    firemage_worker_sandbox::confine(2, 384)?;
    let control = unsafe { UnixDatagram::from_raw_fd(3) };
    control.set_read_timeout(Some(DEADLINE))?;
    let (command, descriptor) = channel::receive(&control, 64)?;
    anyhow::ensure!(command == b"import-v1", "invalid credential import command");
    let mut stream = UnixStream::from(
        descriptor.ok_or_else(|| anyhow::anyhow!("missing credential import channel"))?,
    );
    stream.set_read_timeout(Some(DEADLINE))?;
    stream.set_write_timeout(Some(DEADLINE))?;
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    anyhow::ensure!(
        length <= MAX_MESSAGE,
        "credential import request exceeds its limit"
    );
    let mut bytes = Zeroizing::new(vec![0; length]);
    stream.read_exact(&mut bytes)?;
    let response = match serde_json::from_slice::<ImportRequest>(&bytes) {
        Ok(request) => crate::import_material(&request).map_err(|error| error.to_string()),
        Err(_) => Err("invalid credential import request".to_owned()),
    };
    let output = Zeroizing::new(
        serde_json::to_vec(&response)
            .map_err(|_| anyhow::anyhow!("cannot encode credential result"))?,
    );
    anyhow::ensure!(
        output.len() <= MAX_MESSAGE,
        "credential result exceeds its limit"
    );
    stream.write_all(&(output.len() as u32).to_be_bytes())?;
    stream.write_all(&output)?;
    Ok(())
}
