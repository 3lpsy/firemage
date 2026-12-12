#![allow(unsafe_code)]
use super::pipe::Lines;
use crate::control::{
    SESSION_UID, as_session, chown_tree, clean, ensure_running, is_root, own_session, remaining,
};
use crate::error::{Failure, Outcome};
use crate::metrics::{ActivityReceiver, BatchTiming};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// One supervised production probe (`firemage-mount-bench --session`) speaking JSON lines.
pub struct Session {
    pub binary: PathBuf,
    pub config: Map<String, Value>,
    pub root: PathBuf,
    pub deadline: Option<Instant>,
    pub hello: Map<String, Value>,
    pub capabilities: BTreeSet<String>,
    pub operations: BTreeMap<String, u64>,
    pub samples: Vec<Value>,
    pub activity: Option<ActivityReceiver>,
    pub batch: Option<Arc<BatchTiming>>,
    pub(super) child: Child,
    pub(super) stdin: Option<ChildStdin>,
    pub(super) lines: Lines,
    pub(super) log_thread: Option<JoinHandle<()>>,
    pub(super) sequence: u64,
    pub(super) closed: bool,
}

fn capped_log(mut stderr: impl Read + Send + 'static, mut log: fs::File) -> JoinHandle<()> {
    thread::spawn(move || {
        let (mut retained, mut block) = (0usize, vec![0; 65536]);
        while let Ok(read) = stderr.read(&mut block) {
            if read == 0 {
                break;
            }
            let keep = read.min((8usize << 20).saturating_sub(retained));
            let _ = log.write_all(&block[..keep]);
            retained += keep;
        }
    })
}

impl Session {
    /// Starts the probe as the session identity and validates its greeting and timing capabilities.
    pub fn open(
        binary: &Path,
        config: &Value,
        log: &Path,
        live_activity: bool,
        deadline: Option<Instant>,
    ) -> Outcome<Self> {
        ensure_running()?;
        let mut config = config
            .as_object()
            .cloned()
            .ok_or_else(|| Failure::failed("session config must be an object"))?;
        let batch_mode = (config.get("batch_timing") == Some(&json!(true)))
            .then(|| config["mode"].as_str().unwrap_or_default().to_owned());
        let mut activity = live_activity
            .then(|| ActivityReceiver::new(batch_mode.as_deref()))
            .transpose()?;
        let fd = activity.as_ref().map(ActivityReceiver::sender_fd);
        if let Some(fd) = fd {
            config.insert("activity_fd".into(), json!(fd));
        }
        let root = PathBuf::from(config["root"].as_str().unwrap_or_default());
        let path = root.join("session.json");
        fs::write(&path, serde_json::to_vec(&config)?)?;
        if is_root() {
            chown_tree(&root, SESSION_UID)?;
        }
        let log_file = fs::File::create(log)?;
        let mut command = clean(binary);
        command
            .arg("--session")
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_session(&mut command);
        if is_root() {
            as_session(&mut command);
        }
        if let Some(fd) = fd {
            // SAFETY: only async-signal-safe fcntl calls between fork and exec.
            unsafe {
                command.pre_exec(move || {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let mut child = command.spawn()?;
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::failed("probe started without its output pipes"));
        };
        let lines = Lines::new(stdout);
        let log_thread = Some(capped_log(stderr, log_file));
        let batch = activity
            .as_ref()
            .and_then(|activity| activity.batch.clone());
        if let Some(activity) = activity.as_mut() {
            activity.start();
        }
        let mut session = Self {
            binary: binary.to_path_buf(),
            config,
            root,
            deadline,
            hello: Map::new(),
            capabilities: BTreeSet::new(),
            operations: BTreeMap::new(),
            samples: Vec::new(),
            activity,
            batch,
            stdin: child.stdin.take(),
            child,
            lines,
            log_thread,
            sequence: 0,
            closed: false,
        };
        if let Err(error) = session.greet() {
            let _ = session.close();
            return Err(error);
        }
        Ok(session)
    }

    fn greet(&mut self) -> Outcome<()> {
        let timeout = self.bounded(30.0)?;
        self.hello = self.lines.next(Duration::from_secs_f64(timeout))?;
        if self.hello.get("schema") != Some(&json!(1)) {
            return Err(Failure::failed(format!(
                "unsupported probe greeting: {}",
                Value::Object(self.hello.clone())
            )));
        }
        self.capabilities = self
            .hello
            .get("capabilities")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if let Some(batch) = self.batch.clone() {
            self.require(&["live-activity"])?;
            if !self.capabilities.contains("batch-timing-v1")
                && !self.capabilities.contains("batch-timing-v2")
            {
                return Err(Failure::failed(
                    "probe lacks supported batch timing capability",
                ));
            }
            batch.bind(
                self.hello.get("pids").unwrap_or(&Value::Null),
                u64::from(self.child.id()),
            );
            batch.wait_initial(self.bounded(3.0)?);
        }
        Ok(())
    }

    /// `limit` seconds, or less when the session's own deadline is closer.
    pub fn bounded(&self, limit: f64) -> Outcome<f64> {
        Ok(match self.deadline {
            Some(deadline) => limit.min(remaining(deadline)?),
            None => limit,
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}
