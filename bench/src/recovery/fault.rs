#![allow(unsafe_code)]
use crate::control::{SESSION_UID, ensure_running};
use crate::error::{Failure, Outcome};
use crate::jsonio::json_line;
use crate::metrics::owned_tree;
use crate::session::readable;
use serde_json::{Value, json};
use std::ffi::CString;
use std::fs;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Accepts the probe's named fault-hook events on a socket inside the case root.
pub struct FaultObserver {
    point: String,
    path: PathBuf,
    peers: Arc<Mutex<Vec<UnixStream>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn peer_credentials(stream: &UnixStream) -> Outcome<(i32, u32)> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a connected socket and a ucred buffer of the declared length.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((credentials.pid, credentials.uid))
}

impl FaultObserver {
    /// Binds through `/proc/self/fd` so deep case roots never exceed the socket path limit.
    pub fn bind(root: &Path, point: &str) -> Outcome<Self> {
        let directory = CString::new(root.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
        // SAFETY: opens a directory descriptor that is closed right after binding.
        let fd = unsafe {
            libc::open(
                directory.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let listener = UnixListener::bind(format!("/proc/self/fd/{fd}/fault.sock"));
        // SAFETY: closes the descriptor opened above exactly once.
        unsafe { libc::close(fd) };
        let listener = listener?;
        listener.set_nonblocking(true)?;
        let (peers, stop) = (
            Arc::new(Mutex::new(Vec::new())),
            Arc::new(AtomicBool::new(false)),
        );
        let (thread_peers, thread_stop) = (Arc::clone(&peers), Arc::clone(&stop));
        let thread = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((peer, _)) => {
                        let _ = peer.set_nonblocking(false);
                        let _ = peer.set_read_timeout(Some(Duration::from_secs(5)));
                        thread_peers
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .push(peer);
                    }
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        });
        Ok(Self {
            point: point.to_owned(),
            path: root.join("fault.sock"),
            peers,
            stop,
            thread: Some(thread),
        })
    }

    pub fn config(&self) -> Value {
        json!({"point": self.point, "occurrence": 1, "socket_path": self.path.to_string_lossy()})
    }

    /// The first event from an owned probe process whose credentials match its claim, within 25 s.
    pub fn observe(&self, probe_pid: i32) -> Outcome<(Value, UnixStream)> {
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            // A stop or expired case ends the wait as stopped or failed, never as missing coverage.
            ensure_running()?;
            let candidates: Vec<UnixStream> = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .iter()
                .filter_map(|peer| peer.try_clone().ok())
                .collect();
            if candidates.is_empty() {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            for mut peer in candidates {
                if !readable(peer.as_raw_fd(), Duration::from_millis(100 / 4))? {
                    continue;
                }
                let mut payload = Vec::new();
                let mut byte = [0u8; 1];
                while !payload.ends_with(b"\n") {
                    if peer.read(&mut byte)? == 0 {
                        break;
                    }
                    payload.push(byte[0]);
                    if payload.len() > 16384 {
                        return Err(Failure::failed("oversized fault hook event"));
                    }
                }
                if payload.is_empty() {
                    self.forget(&peer);
                    continue;
                }
                let event = Value::Object(json_line(&payload, 16384)?);
                let (pid, uid) = peer_credentials(&peer)?;
                if event["pid"].as_i64() != Some(i64::from(pid))
                    || uid != SESSION_UID
                    || event["point"] != self.point.as_str()
                {
                    return Err(Failure::failed(
                        "fault event differs from Unix peer credentials",
                    ));
                }
                if !owned_tree(&[probe_pid]).contains(&pid) {
                    return Err(Failure::failed(
                        "fault emitter is not an owned probe process",
                    ));
                }
                return Ok((event, peer));
            }
        }
        Err(Failure::unsupported(
            "named fault was not observed; a timeout does not establish coverage",
        ))
    }

    fn forget(&self, closed: &UnixStream) {
        let inode = |stream: &UnixStream| {
            fs::metadata(format!("/proc/self/fd/{}", stream.as_raw_fd()))
                .ok()
                .map(|meta| std::os::unix::fs::MetadataExt::ino(&meta))
        };
        let target = inode(closed);
        self.peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .retain(|peer| inode(peer) != target);
    }

    pub fn close(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
        let _ = fs::remove_file(&self.path);
    }
}
