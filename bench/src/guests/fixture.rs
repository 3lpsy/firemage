use crate::error::{Failure, Outcome};
use firemage_test_host::guest::{definition, merged};
use firemage_test_host::host::{Host, IdRange, Vmm};
use firemage_test_host::session::Session;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{PermissionsExt, lchown};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn failed(error: anyhow::Error) -> Failure {
    Failure::failed(format!("{error:#}"))
}

/// The prepared host the outer controller hands to the guest suite inside the private namespace.
pub fn describe(host: &Host) -> Value {
    json!({"tag": host.tag, "root": host.root, "firemage": host.firemage, "guest_helper": host.guest_helper,
        "firecracker": host.vmm.firecracker, "jailer": host.vmm.jailer, "kernel": host.kernel, "rootfs": host.rootfs,
        "alpine_tar": host.alpine_tar, "id_base": host.ids.base, "id_count": host.ids.count})
}

/// Rebuilds the outer controller's prepared host from its description file.
pub fn load(description: &Path) -> Outcome<Host> {
    let value: Value = serde_json::from_slice(&fs::read(description)?)?;
    let path = |key: &str| {
        value[key]
            .as_str()
            .map(PathBuf::from)
            .ok_or_else(|| Failure::failed(format!("prepared host lacks {key}")))
    };
    let id = |key: &str| {
        value[key]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .ok_or_else(|| Failure::failed(format!("prepared host lacks {key}")))
    };
    Ok(Host {
        tag: value["tag"].as_str().unwrap_or_default().to_owned(),
        root: path("root")?,
        firemage: path("firemage")?,
        guest_helper: path("guest_helper")?,
        vmm: Vmm {
            firecracker: path("firecracker")?,
            jailer: path("jailer")?,
        },
        kernel: path("kernel")?,
        rootfs: path("rootfs")?,
        alpine_tar: path("alpine_tar")?,
        ids: IdRange {
            base: id("id_base")?,
            count: id("id_count")?,
        },
    })
}

/// One `firemage serve` session on the shared prepared host, with the API timings the suite reports.
pub struct GuestHost<'h> {
    host: &'h Host,
    session: Session<'h>,
    samples: Mutex<Vec<Value>>,
}

impl<'h> GuestHost<'h> {
    /// Starts the benchmark's server session on the host the outer controller prepared.
    pub fn open(host: &'h Host) -> Outcome<Self> {
        let session = Session::start(host, "mount-bench").map_err(failed)?;
        Ok(Self {
            host,
            session,
            samples: Mutex::default(),
        })
    }

    fn timed(
        &self,
        method: &str,
        path: &str,
        call: impl FnOnce(&Session<'h>) -> anyhow::Result<Value>,
    ) -> Outcome<Value> {
        let started = Instant::now();
        let value = call(&self.session).map_err(failed)?;
        self.samples.lock().unwrap_or_else(|poison| poison.into_inner()).push(json!({"method": method, "path": path, "wall_ns": started.elapsed().as_nanos() as u64}));
        Ok(value)
    }

    pub fn get(&self, path: &str) -> Outcome<Value> {
        self.timed("GET", path, |session| session.get(path))
    }

    /// A local mount source under the session's policy root, owned by the reserved identity.
    pub fn mount(&self, name: &str) -> Outcome<(String, PathBuf)> {
        let path = self.session.mount_root.join(name);
        fs::create_dir(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        self.own(&path)?;
        let body = json!({"name": name, "source": {"kind": "local", "path": path}, "ignore": [], "conflict_policy": "host-wins",
            "limits": {"max_entries": 100000, "max_file_bytes": 256u64 << 20, "max_total_bytes": 1u64 << 30}});
        let item = self.timed("POST", "/v1/mounts", |session| {
            session.post("/v1/mounts", &body)
        })?;
        let id = item["id"]
            .as_str()
            .ok_or_else(|| Failure::failed("created mount has no id"))?
            .to_owned();
        Ok((id, path))
    }

    pub fn own(&self, root: &Path) -> Outcome<()> {
        let base = self.host.ids.base;
        lchown(root, Some(base), Some(base))?;
        if fs::symlink_metadata(root)?.is_dir() {
            for entry in fs::read_dir(root)? {
                self.own(&entry?.path())?;
            }
        }
        Ok(())
    }

    /// A persistent 256 MiB guest running `script` with the given mounts on the shared root filesystem.
    pub fn define(&self, name: &str, script: &str, mounts: &Value) -> Outcome<String> {
        let spec = merged(
            definition(name, script, &self.host.rootfs),
            json!({"kind": "persistent", "memory_mib": 256, "mount_init": "managed-v1", "mounts": mounts}),
        );
        self.session.define(&spec).map_err(failed)
    }

    pub fn action(&self, vm: &str, action: &str) -> Outcome<Value> {
        self.timed("POST", "/v1/vms/{id}/actions", |session| {
            session.action(vm, action)
        })
    }

    pub fn console(&self, vm: &str) -> Outcome<String> {
        let path = self.session.data.join("vms").join(vm).join("serial.log");
        Ok(fs::read(path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default())
    }

    /// The `firemage serve` process of this session, found by its private data directory.
    pub fn server_pid(&self) -> Outcome<i32> {
        let data = self.session.data.as_os_str().as_encoded_bytes().to_vec();
        for entry in fs::read_dir("/proc")?.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<i32>().ok())
            else {
                continue;
            };
            let Ok(command) = fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            let arguments: Vec<&[u8]> = command.split(|byte| *byte == 0).collect();
            if arguments.contains(&&b"serve"[..]) && arguments.contains(&data.as_slice()) {
                return Ok(pid);
            }
        }
        Err(Failure::failed("benchmark daemon process is not running"))
    }

    pub fn data_dir(&self) -> PathBuf {
        self.session.data.clone()
    }

    pub fn api_samples(&self) -> Vec<Value> {
        self.samples
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Copies guest consoles to the results, then deletes the guests and disposes the session.
    pub fn close(self, results: &Path) -> Outcome<()> {
        let session = self.session;
        if let Ok(entries) = fs::read_dir(session.data.join("vms")) {
            for entry in entries.flatten() {
                let _ = fs::copy(
                    entry.path().join("serial.log"),
                    results.join(format!(
                        "mount-bench-{}.log",
                        entry.file_name().to_string_lossy()
                    )),
                );
            }
        }
        let _ = fs::copy(
            session.directory.join("server.log"),
            results.join("mount-bench-daemon.log"),
        );
        session.close().map_err(failed)
    }
}

impl GuestHost<'_> {
    /// Starts every guest at once through the shared HTTPS client while polling the VM list.
    pub fn start_all(&self, vms: &[String]) -> Outcome<Vec<Value>> {
        let api = self.session.api().map_err(failed)?;
        std::thread::scope(|scope| {
            let handles: Vec<_> = vms
                .iter()
                .map(|vm| {
                    scope.spawn(move || {
                        api.post_slow(
                            &format!("/v1/vms/{vm}/actions"),
                            &json!({"action": "start"}),
                            Duration::from_secs(450),
                        )
                    })
                })
                .collect();
            while !handles.iter().all(|handle| handle.is_finished()) {
                self.get("/v1/vms?limit=10")?;
                std::thread::sleep(Duration::from_millis(100));
            }
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .map_err(|_| Failure::failed("guest start panicked"))?
                        .map_err(failed)
                })
                .collect()
        })
    }
}
