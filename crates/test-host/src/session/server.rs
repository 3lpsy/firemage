//! A server session: private directory, operator bootstrap, `firemage serve` over HTTPS and its
//! disposal. Each session owns a disjoint identity slice, route table and rule priority.
#![allow(unsafe_code)]

use super::Api;
use crate::{
    host::{Host, SessionSlot},
    process, wait,
};
use anyhow::{Context, bail};
use serde_json::json;
use std::{
    cell::RefCell,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

pub const OPERATOR: &str = "operator";
pub const PASSWORD: &str = "acceptance-password-123";

pub struct Session<'h> {
    pub host: &'h Host,
    pub slot: SessionSlot,
    pub directory: PathBuf,
    pub data: PathBuf,
    pub kernels: PathBuf,
    /// The mount policy's only root, owned by the reserved range's first identity.
    pub mount_root: PathBuf,
    pub certificate: PathBuf,
    pub cgroup_parent: String,
    pub port: u16,
    pub(super) env: Vec<(String, String)>,
    server: Option<Child>,
    pub(super) api: Option<Api>,
    pub(super) vms: RefCell<Vec<String>>,
    pub(super) networks: RefCell<Vec<String>>,
}

impl<'h> Session<'h> {
    /// Bootstraps the operator, starts the server and logs in; a failed start is disposed.
    pub fn start(host: &'h Host, name: &str) -> anyhow::Result<Self> {
        Self::start_in(host, name, host.default_slot())
    }

    /// Starts a session in a disjoint `slot` so multiple sessions can run concurrently.
    pub fn start_in(host: &'h Host, name: &str, slot: SessionSlot) -> anyhow::Result<Self> {
        let directory = host.root.join("sessions").join(name);
        std::fs::create_dir_all(directory.parent().context("sessions")?)?;
        std::fs::create_dir(&directory).with_context(|| format!("session {name}"))?;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755))?;
        let mut session = Self::new(host, name, directory, slot)?;
        match session.boot() {
            Ok(()) => Ok(session),
            Err(error) => {
                session.diagnostics();
                if let Err(cleanup) = session.close() {
                    eprintln!("session {name} cleanup after a failed start: {cleanup:#}");
                }
                Err(error)
            }
        }
    }

    fn new(
        host: &'h Host,
        name: &str,
        directory: PathBuf,
        slot: SessionSlot,
    ) -> anyhow::Result<Self> {
        let base = slot.ids.base;
        let mount_root = directory.join("mount-sources");
        std::fs::create_dir(&mount_root)?;
        std::os::unix::fs::chown(&mount_root, Some(base), Some(base))?;
        std::fs::set_permissions(&mount_root, std::fs::Permissions::from_mode(0o755))?;
        let kernels = directory.join("kernels");
        std::fs::create_dir(&kernels)?;
        std::fs::copy(&host.kernel, kernels.join("kernel"))?;
        let identity = crate::tls::self_signed(&["127.0.0.1", "::1", "localhost"])?;
        let certificate = directory.join("cert.pem");
        std::fs::write(&certificate, &identity.certificate_pem)?;
        let key = directory.join("key.pem");
        std::fs::write(&key, &identity.key_pem)?;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/sbin:/usr/bin".into());
        let env = [
            ("PATH", path),
            ("HOME", directory.join("home").display().to_string()),
            (
                "XDG_CONFIG_HOME",
                directory.join("config").display().to_string(),
            ),
            ("RUST_LOG", "info".into()),
            (
                "FIREMAGE_FIRECRACKER",
                host.vmm.firecracker.display().to_string(),
            ),
            ("FIREMAGE_JAILER", host.vmm.jailer.display().to_string()),
            ("FIREMAGE_OUTBOUND_PRIVATE_HOSTS", "127.0.0.1".into()),
            (
                "FIREMAGE_MOUNT_POLICY",
                format!(
                    "allow_remote = true\nroots = [{{path = \"{}\", uid = {base}, gid = {base}}}]\nworker_uid = {base}\nworker_gid = {base}\n",
                    mount_root.display()
                ),
            ),
            (
                "FIREMAGE_SERVICE_MAP_POLICY",
                format!(
                    "enabled = true\nworker_uid = {base}\nworker_gid = {base}\n\
                     [[grants]]\naddresses = [\"127.0.0.1/32\"]\n\
                     ports = [{{ first = 20000, last = 59999 }}]\n\
                     modes = [\"tcp\", \"udp\", \"http\"]\nallow_udp = true\n"
                ),
            ),
            (
                "FIREMAGE_CREDENTIAL_WORKERS",
                format!("uid = {base}\ngid = {base}\nmax_workers_per_vm = 8\n"),
            ),
        ];
        Ok(Self {
            data: directory.join("data"),
            cgroup_parent: format!("firemage-{}-{name}", host.tag),
            env: env.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            server: None,
            api: None,
            vms: RefCell::default(),
            networks: RefCell::default(),
            host,
            slot,
            directory,
            kernels,
            mount_root,
            certificate,
            port,
        })
    }

    pub fn base(&self) -> String {
        format!("https://127.0.0.1:{}", self.port)
    }

    /// Flags `serve` and `direct` share, so disposal sees the same jails, cgroups and routes.
    pub fn runtime_arguments(&self) -> Vec<String> {
        let ids = self.slot.ids;
        vec![
            "--jailer-uid-base".into(),
            ids.base.to_string(),
            "--jailer-uid-count".into(),
            ids.count.to_string(),
            "--jailer-cgroup-parent".into(),
            self.cgroup_parent.clone(),
            "--local-asset-roots".into(),
            self.host.root.display().to_string(),
            "--kernel-dir".into(),
            self.kernels.display().to_string(),
            "--network-route-table".into(),
            self.slot.route_table.to_string(),
            "--network-rule-priority".into(),
            self.slot.rule_priority.to_string(),
        ]
    }

    /// A `firemage` command with only the session's environment.
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.host.firemage);
        command
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        command
    }

    fn boot(&mut self) -> anyhow::Result<()> {
        let mut command = self.command();
        command
            .args(["user", "bootstrap", OPERATOR, "--data-dir"])
            .arg(&self.data);
        super::answer_password_prompts(&mut command, PASSWORD, 2, Duration::from_secs(60))?;
        self.start_server()
    }

    pub fn start_server(&mut self) -> anyhow::Result<()> {
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.directory.join("server.log"))?;
        let mut command = self.command();
        command
            .arg("serve")
            .args(["--listen", &format!("127.0.0.1:{}", self.port)])
            .arg("--data-dir")
            .arg(&self.data)
            .arg("--tls-cert")
            .arg(&self.certificate)
            .arg("--tls-key")
            .arg(self.directory.join("key.pem"))
            .args(self.runtime_arguments())
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        // SAFETY: prctl only marks the child; if this session dies, the daemon stops with it.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let anonymous = Api::new(&self.base(), &std::fs::read(&self.certificate)?)?;
        let server = self
            .server
            .insert(command.spawn().context("firemage serve did not start")?);
        let ready = wait::condition("HTTPS readiness", Duration::from_secs(30), || {
            if let Some(status) = server.try_wait()? {
                bail!("firemage serve exited ({status}); see server.log");
            }
            Ok(anonymous
                .get("/health")
                .is_ok_and(|health| health["status"] == "ok"))
        });
        ready?;
        let login = json!({"username": OPERATOR, "password": PASSWORD});
        let token = anonymous.post("/v1/auth/login", &login)?["token"]
            .as_str()
            .context("login returned no token")?
            .to_owned();
        self.api = Some(anonymous.with_token(token));
        Ok(())
    }

    /// SIGTERM, then SIGKILL after ten seconds.
    pub fn stop_server(&mut self) {
        self.api = None;
        if let Some(mut server) = self.server.take() {
            // SAFETY: signals a child this session spawned and has not reaped.
            unsafe { libc::kill(server.id() as libc::pid_t, libc::SIGTERM) };
            if process::wait_through_stop(&mut server, Duration::from_secs(10)).is_err() {
                eprintln!("firemage serve ignored SIGTERM and was killed");
            }
        }
    }

    /// Sets or replaces an environment variable passed to subsequent `firemage` commands.
    pub fn set_env(&mut self, key: &str, value: String) {
        if let Some((_, existing)) = self.env.iter_mut().find(|(name, _)| name == key) {
            *existing = value;
        } else {
            self.env.push((key.to_owned(), value));
        }
    }

    pub fn restart_server(&mut self) -> anyhow::Result<()> {
        self.stop_server();
        self.start_server()
    }

    /// Deletes tracked guests and networks, stops the server, then disposes through `direct`.
    pub fn close(mut self) -> anyhow::Result<()> {
        if let Some(api) = &self.api {
            for vm in self.vms.borrow().iter().rev() {
                let _ = api.post(&format!("/v1/vms/{vm}/actions"), &json!({"action": "stop"}));
                let _ = api.delete(&format!("/v1/vms/{vm}"));
            }
            for network in self.networks.borrow().iter() {
                let _ = api.delete(&format!("/v1/networks/{network}"));
            }
        }
        self.stop_server();
        let mut errors = Vec::new();
        if self.data.exists()
            && let Err(error) = crate::cleanup::dispose(&self)
        {
            errors.push(format!("{error:#}"));
        }
        for parent in [
            self.cgroup_parent.clone(),
            format!("{}-services", self.cgroup_parent),
        ] {
            if let Err(error) = crate::cleanup::remove_cgroup(&parent) {
                errors.push(format!("{error:#}"));
            }
        }
        if !errors.is_empty() {
            bail!(
                "session {} kept: {}",
                self.directory.display(),
                errors.join("; ")
            );
        }
        std::fs::remove_dir_all(&self.directory)
            .with_context(|| format!("remove {}", self.directory.display()))
    }
}
