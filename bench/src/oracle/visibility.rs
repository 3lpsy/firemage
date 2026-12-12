#![allow(unsafe_code)]
use crate::error::{Failure, Outcome};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The destination file whose first correct appearance a sync's visibility latency measures.
#[derive(Clone, Debug)]
pub struct Sentinel {
    pub path: PathBuf,
    pub sha256: String,
    pub size: u64,
}

#[derive(Default)]
struct Shared {
    origin: Mutex<Option<Instant>>,
    ready: Condvar,
    done: AtomicBool,
    first_ns: Mutex<Option<u64>>,
    oracle_cpu_ns: Mutex<Option<u64>>,
    error: Mutex<Option<String>>,
}

/// Observes a sentinel on its own thread from the first sync's start until the phase ends.
pub struct Visibility {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

fn thread_cpu_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes into a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

/// Whether the sentinel holds the expected bytes unchanged across the read; a missing or
/// directory path is simply not visible yet, and every other error stops the observer.
fn correct(sentinel: &Sentinel) -> std::io::Result<bool> {
    let pending = |error: &std::io::Error| {
        matches!(error.kind(), ErrorKind::NotFound | ErrorKind::IsADirectory)
    };
    let before = match fs::symlink_metadata(&sentinel.path) {
        Ok(metadata) => metadata,
        Err(error) if pending(&error) => return Ok(false),
        Err(error) => return Err(error),
    };
    if !before.is_file() || before.len() != sentinel.size {
        return Ok(false);
    }
    let mut file = match fs::File::open(&sentinel.path) {
        Ok(file) => file,
        Err(error) if pending(&error) => return Ok(false),
        Err(error) => return Err(error),
    };
    let (mut hasher, mut block) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
    }
    let after = file.metadata()?;
    let identity = |meta: &fs::Metadata| {
        (
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
        )
    };
    Ok(hex::encode(hasher.finalize()) == sentinel.sha256 && identity(&before) == identity(&after))
}

fn observe(shared: &Shared, sentinel: &Sentinel) {
    let origin = {
        let mut origin = shared
            .origin
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        while origin.is_none() && !shared.done.load(Ordering::SeqCst) {
            origin = shared
                .ready
                .wait(origin)
                .unwrap_or_else(|poison| poison.into_inner());
        }
        *origin
    };
    let Some(origin) = origin else { return };
    let cpu = thread_cpu_ns();
    loop {
        let checked = Instant::now();
        match correct(sentinel) {
            Ok(false) => {}
            Ok(true) => {
                *shared
                    .first_ns
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) =
                    Some((checked - origin).as_nanos() as u64);
                break;
            }
            Err(error) => {
                *shared
                    .error
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) =
                    Some(format!("visibility oracle: {error}"));
                break;
            }
        }
        if shared.done.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    *shared
        .oracle_cpu_ns
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(thread_cpu_ns() - cpu);
}

impl Visibility {
    pub fn new(sentinel: Option<Sentinel>) -> Self {
        let shared = Arc::new(Shared::default());
        let thread = sentinel.map(|sentinel| {
            let shared = Arc::clone(&shared);
            thread::spawn(move || observe(&shared, &sentinel))
        });
        Self { shared, thread }
    }

    /// Fixes the visibility origin at the first measured sync start.
    pub fn start(&self, origin: Instant) {
        let mut slot = self
            .shared
            .origin
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if slot.is_none() {
            *slot = Some(origin);
            self.shared.ready.notify_all();
        }
    }

    /// Stops the observer and returns `first_correct_visibility_ns` and its oracle CPU.
    pub fn finish(mut self) -> Outcome<(Option<u64>, Option<u64>)> {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !thread.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            if !thread.is_finished() {
                return Err(Failure::failed("visibility oracle failed to stop"));
            }
            thread
                .join()
                .map_err(|_| Failure::failed("visibility oracle panicked"))?;
        }
        if let Some(error) = self
            .shared
            .error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            return Err(Failure::failed(error));
        }
        let first = *self
            .shared
            .first_ns
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let cpu = *self
            .shared
            .oracle_cpu_ns
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        Ok((first, cpu))
    }
}

impl Visibility {
    // Holding the origin lock keeps the waiting observer from missing the wakeup.
    fn stop(&self) {
        let _origin = self
            .shared
            .origin
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.shared.done.store(true, Ordering::SeqCst);
        self.shared.ready.notify_all();
    }
}

impl Drop for Visibility {
    fn drop(&mut self) {
        self.stop();
    }
}
