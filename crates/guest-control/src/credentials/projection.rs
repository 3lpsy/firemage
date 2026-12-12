#![allow(unsafe_code)]
use firemage_guest_control_protocol::CredentialProjections;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    net::SocketAddr,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
            net::UnixListener,
        },
    },
    path::Path,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};
const ROOT: &str = "/run/firemage/credentials";
static ACTIVE: LazyLock<Mutex<Vec<Listener>>> = LazyLock::new(Mutex::default);
struct Listener {
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    socket: String,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.socket);
        if let Some(path) = Path::new(&self.socket).parent() {
            for name in [
                "key.pub",
                "key-cert.pub",
                "known_hosts",
                "config",
                "sign",
                "gitconfig",
            ] {
                let _ = fs::remove_file(path.join(name));
            }
            let _ = fs::remove_dir(path);
        }
    }
}
pub(crate) fn replace(input: &CredentialProjections) -> io::Result<Option<String>> {
    input.ensure_valid()?;
    firemage_guest_workload::ensure_root()?;
    let root = directory(ROOT)?;
    let mut active = ACTIVE
        .lock()
        .map_err(|_| io::Error::other("credential projection lock failed"))?;
    active.clear();
    let mut pending = Vec::new();
    let mut git = None;
    for binding in &input.bindings {
        let path = format!("{ROOT}/{}", binding.alias);
        let directory = directory(&path)?;
        public_file(&directory, "key.pub", binding.public_key.as_bytes())?;
        if let Some(certificate) = &binding.certificate {
            public_file(&directory, "key-cert.pub", certificate.as_bytes())?;
        }
        public_file(&directory, "known_hosts", binding.known_hosts.as_bytes())?;
        let config = binding.ssh_configuration(&path)?;
        public_file(&directory, "config", config.as_bytes())?;
        if binding.configure_git {
            public_file(
                &directory,
                "sign",
                format!("#!/bin/sh\nSSH_AUTH_SOCK=\"{path}/agent.sock\" exec ssh-keygen \"$@\"\n")
                    .as_bytes(),
            )?;
            fs::set_permissions(
                format!("/proc/self/fd/{}/sign", directory.as_raw_fd()),
                fs::Permissions::from_mode(0o755),
            )?;
            let content = format!(
                "[include]\n\tpath = ~/.gitconfig\n[gpg]\n\tformat = ssh\n[gpg \"ssh\"]\n\tprogram = {path}/sign\n[user]\n\tsigningKey = {path}/key.pub\n[commit]\n\tgpgSign = true\n[tag]\n\tgpgSign = true\n"
            );
            public_file(&directory, "gitconfig", content.as_bytes())?;
            git = Some(format!("{path}/gitconfig"));
        }
        let user = firemage_guest_session::session::resolve_user(&binding.user)?;
        let socket = format!("{path}/agent.sock");
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(format!(
            "/proc/self/fd/{}/agent.sock",
            directory.as_raw_fd()
        ))?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
        let name = std::ffi::CString::new(socket.as_bytes())?;
        if unsafe { libc::lchown(name.as_ptr(), user.uid, user.gid) } < 0 {
            return Err(io::Error::last_os_error());
        }
        listener.set_nonblocking(true)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = cancel.clone();
        let target = SocketAddr::new(input.gateway, input.broker_port);
        let id = binding.binding;
        let thread = std::thread::Builder::new()
            .name("credential-agent".into())
            .spawn(move || {
                while !thread_cancel.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let Some(permit) = super::relay::acquire() else {
                                continue;
                            };
                            let cancel = thread_cancel.clone();
                            let _ = std::thread::Builder::new()
                                .name("credential-relay".into())
                                .spawn(move || {
                                    let _ = super::relay::serve(stream, target, id, cancel, permit);
                                });
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(20))
                        }
                        Err(_) => break,
                    }
                }
            })?;
        pending.push(Listener {
            cancel,
            thread: Some(thread),
            socket,
        });
    }
    public_file(
        &root,
        "config",
        input
            .bindings
            .iter()
            .filter(|binding| binding.host.is_some())
            .map(|binding| format!("Include {ROOT}/{}/config\n", binding.alias))
            .collect::<String>()
            .as_bytes(),
    )?;
    *active = pending;
    Ok(git)
}
fn directory(path: &str) -> io::Result<File> {
    firemage_guest_workload::directory_checked(path, false, |file| {
        let meta = file.metadata()?;
        if meta.uid() != 0 || meta.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "credential directory must be owned by root and not writable by other users",
            ));
        }
        Ok(())
    })
}
fn public_file(directory: &File, name: &str, bytes: &[u8]) -> io::Result<()> {
    let base = format!("/proc/self/fd/{}", directory.as_raw_fd());
    let temporary = format!("{base}/.{}.tmp", uuid::Uuid::new_v4());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&temporary)?;
    file.write_all(bytes)?;
    drop(file);
    fs::rename(&temporary, Path::new(&base).join(name))
}
