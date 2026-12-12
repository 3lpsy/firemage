#![cfg(test)]
#![allow(unsafe_code)]
use firemage_unix_tunnel::{Grant, ReservedPeers, ResolvedGrant, authorize, connect};
use libtest_mimic::{Arguments, Trial};
use std::{
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--private-executable-fixture") {
        run().unwrap();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--internal-unix-connector") {
        if is_handoff_fixture() {
            handoff_helper();
        }
        firemage_unix_tunnel::run_inherited().unwrap();
        return;
    }
    libtest_mimic::run(
        &Arguments::from_args(),
        vec![
            // Requires a home directory without shared-writable ancestors.
            Trial::test(
                "connector_identity_restart_rejection_and_cancellation",
                || run().map_err(|e| e.to_string().into()),
            )
            .with_ignored_flag(true),
            Trial::test("connector_from_root_private_executable_directory", || {
                private_executable().map_err(|error| error.to_string().into())
            })
            .with_ignored_flag(unsafe { libc::geteuid() } != 0),
        ],
    )
    .exit();
}

fn private_executable() -> anyhow::Result<()> {
    anyhow::ensure!(unsafe { libc::geteuid() } == 0, "this check requires root");
    let directory = tempfile::tempdir()?;
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))?;
    let executable = directory.path().join("connector-test");
    std::fs::copy(std::env::current_exe()?, &executable)?;
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))?;
    let status = std::process::Command::new(executable)
        .arg("--private-executable-fixture")
        .status()?;
    anyhow::ensure!(
        status.success(),
        "connector failed under root-private executable directory"
    );
    Ok(())
}

struct Fixture {
    _directory: tempfile::TempDir,
    grant: Grant,
}
impl Fixture {
    fn new() -> anyhow::Result<Self> {
        let peer_uid = unsafe { libc::getuid() };
        let (uid, gid, base) = if peer_uid == 0 {
            (65534, 65534, std::path::PathBuf::from("/run"))
        } else {
            (
                peer_uid,
                unsafe { libc::getgid() },
                std::env::var_os("HOME")
                    .ok_or_else(|| anyhow::anyhow!("HOME unavailable"))?
                    .into(),
            )
        };
        let directory = tempfile::tempdir_in(base)?;
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755))?;
        let grant = Grant {
            name: "test".into(),
            path: directory.path().join("socket"),
            owners: vec!["11111111-1111-4111-8111-111111111111".into()],
            uid,
            gid,
            peer_uid: Some(peer_uid),
        };
        Ok(Self {
            _directory: directory,
            grant,
        })
    }
    fn resolved(&self) -> anyhow::Result<ResolvedGrant> {
        authorize(
            std::slice::from_ref(&self.grant),
            &ReservedPeers::default(),
            &self.grant.owners[0],
            "test",
        )
    }
    fn listen(&self) -> anyhow::Result<UnixListener> {
        let listener = UnixListener::bind(&self.grant.path)?;
        std::fs::set_permissions(&self.grant.path, std::fs::Permissions::from_mode(0o666))?;
        listener.set_nonblocking(true)?;
        Ok(listener)
    }
}

fn serve(
    listener: UnixListener,
    uid: u32,
    gid: u32,
    reply: u8,
) -> std::thread::JoinHandle<anyhow::Result<()>> {
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(error) => return Err(error.into()),
            }
        };
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        stream.set_write_timeout(Some(Duration::from_secs(15)))?;
        let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
        let mut len = size_of_val(&credentials) as libc::socklen_t;
        anyhow::ensure!(
            unsafe {
                libc::getsockopt(
                    stream.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_PEERCRED,
                    (&mut credentials as *mut libc::ucred).cast(),
                    &mut len,
                )
            } == 0
        );
        anyhow::ensure!(credentials.uid == uid && credentials.gid == gid);
        if unsafe { libc::getuid() } == 0 {
            let mut groups = [0u32; 64];
            let mut length = size_of_val(&groups) as libc::socklen_t;
            anyhow::ensure!(
                unsafe {
                    libc::getsockopt(
                        stream.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_PEERGROUPS,
                        groups.as_mut_ptr().cast(),
                        &mut length,
                    )
                } == 0
            );
            anyhow::ensure!(length == 0, "connector retained supplementary groups");
        }
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes == [0, 255, 3, 0]);
        stream.write_all(&[reply, 0, 255])?;
        Ok(())
    })
}

fn run() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let grant = fixture.resolved()?;
        if fixture.grant.peer_uid != Some(0) {
            let mut other_identity = fixture.grant.clone();
            other_identity.uid += 1;
            let other_identity = authorize(
                &[other_identity],
                &ReservedPeers::default(),
                &fixture.grant.owners[0],
                "test",
            )?;
            anyhow::ensure!(
                connect(&other_identity, &CancellationToken::new())
                    .await
                    .is_err()
            );
        }
        anyhow::ensure!(connect(&grant, &CancellationToken::new()).await.is_err());
        // Discovery: as root the owner is proven and pinned; unprivileged it is the connector itself.
        let mut omitted = fixture.grant.clone();
        omitted.peer_uid = None;
        let discovered = authorize(
            &[omitted],
            &ReservedPeers::default(),
            &fixture.grant.owners[0],
            "test",
        )?;
        let is_root = fixture.grant.peer_uid == Some(0);
        if !is_root {
            let listener = fixture.listen()?;
            anyhow::ensure!(
                connect(&discovered, &CancellationToken::new())
                    .await
                    .is_err()
            );
            anyhow::ensure!(listener.accept().is_err());
            let detail =
                firemage_unix_tunnel::last_failure(&fixture.grant.path).unwrap_or_default();
            anyhow::ensure!(detail.contains("connector identity"), "{detail}");
            drop(listener);
            std::fs::remove_file(&fixture.grant.path)?;
        }
        for reply in [5, 6] {
            let listener = fixture.listen()?;
            let server = serve(listener, fixture.grant.uid, fixture.grant.gid, reply);
            let target = if reply == 6 && is_root {
                &discovered
            } else {
                &grant
            };
            let connection = connect(target, &CancellationToken::new()).await;
            if let Ok(mut stream) = connection {
                stream.write_all(&[0, 255, 3, 0]).await?;
                stream.shutdown().await?;
                let mut bytes = Vec::new();
                stream.read_to_end(&mut bytes).await?;
                anyhow::ensure!(bytes == [reply, 0, 255]);
            } else {
                server.join().unwrap()?;
                return Err(connection.err().unwrap());
            }
            server.join().unwrap()?;
            std::fs::remove_file(&fixture.grant.path)?;
        }
        let listener = fixture.listen()?;
        std::fs::set_permissions(&fixture.grant.path, std::fs::Permissions::from_mode(0o000))?;
        anyhow::ensure!(connect(&grant, &CancellationToken::new()).await.is_err());
        anyhow::ensure!(listener.accept().is_err());
        std::fs::set_permissions(&fixture.grant.path, std::fs::Permissions::from_mode(0o666))?;
        let mut wrong = fixture.grant.clone();
        wrong.peer_uid = fixture.grant.peer_uid.map(|uid| uid + 1);
        let wrong = authorize(
            &[wrong],
            &ReservedPeers::default(),
            &fixture.grant.owners[0],
            "test",
        )?;
        anyhow::ensure!(connect(&wrong, &CancellationToken::new()).await.is_err());
        anyhow::ensure!(listener.accept().is_err());
        if fixture.grant.peer_uid == Some(0) {
            let raw = std::ffi::CString::new(fixture.grant.path.as_os_str().as_encoded_bytes())?;
            anyhow::ensure!(
                unsafe { libc::chown(raw.as_ptr(), fixture.grant.uid, fixture.grant.gid) } == 0
            );
            let mut wrong_peer = fixture.grant.clone();
            wrong_peer.peer_uid = Some(fixture.grant.uid);
            let resolved = authorize(
                &[wrong_peer],
                &ReservedPeers::default(),
                &fixture.grant.owners[0],
                "test",
            )?;
            anyhow::ensure!(connect(&resolved, &CancellationToken::new()).await.is_err());
            // The leaf now passes metadata validation; the root listener still fails SO_PEERCRED.
            let (mut rejected, _) = listener.accept()?;
            rejected.set_read_timeout(Some(Duration::from_secs(2)))?;
            anyhow::ensure!(rejected.read(&mut [0])? == 0);
        }
        drop(listener);
        std::fs::remove_file(&fixture.grant.path)?;
        std::os::unix::fs::symlink("missing", &fixture.grant.path)?;
        anyhow::ensure!(connect(&grant, &CancellationToken::new()).await.is_err());
        std::fs::remove_file(&fixture.grant.path)?;
        let listener = fixture.listen()?;
        anyhow::ensure!(unsafe { libc::listen(listener.as_raw_fd(), 0) } == 0);
        let _queued = UnixStream::connect(&fixture.grant.path)?;
        let cancel = CancellationToken::new();
        let pending = connect(&grant, &cancel);
        let cancel_soon = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel.cancel();
        };
        let (result, _) = tokio::join!(pending, cancel_soon);
        anyhow::ensure!(result.is_err());
        anyhow::ensure!(children()?.is_empty());
        let timed_out = connect(&grant, &CancellationToken::new())
            .await
            .unwrap_err();
        anyhow::ensure!(timed_out.to_string().contains("timed out"));
        anyhow::ensure!(children()?.is_empty());
        let mut handoff = fixture.grant.clone();
        handoff.path = fixture._directory.path().join("handoff");
        let handoff_listener = tokio::net::UnixListener::bind(&handoff.path)?;
        std::fs::set_permissions(&handoff.path, std::fs::Permissions::from_mode(0o666))?;
        let handoff = authorize(
            &[handoff],
            &ReservedPeers::default(),
            &fixture.grant.owners[0],
            "test",
        )?;
        let cancel = CancellationToken::new();
        let (result, observed) = tokio::join!(connect(&handoff, &cancel), async {
            let (mut socket, _) = handoff_listener.accept().await?;
            anyhow::ensure!(socket.read_u8().await? == 42);
            cancel.cancel();
            Ok::<_, anyhow::Error>(())
        });
        observed?;
        anyhow::ensure!(result.is_err());
        anyhow::ensure!(children()?.is_empty());
        Ok::<_, anyhow::Error>(())
    })
}

fn children() -> anyhow::Result<String> {
    let mut children = String::new();
    for task in std::fs::read_dir("/proc/self/task")? {
        if let Ok(value) = std::fs::read_to_string(task?.path().join("children")) {
            children.push_str(value.trim());
        }
    }
    Ok(children)
}

fn is_handoff_fixture() -> bool {
    let mut data = [0u8; 8192];
    let n = unsafe { libc::recv(3, data.as_mut_ptr().cast(), data.len(), libc::MSG_PEEK) };
    if n <= 0 {
        return false;
    }
    serde_json::from_slice::<serde_json::Value>(&data[..n as usize])
        .ok()
        .and_then(|v| v["path"].as_str().map(|p| p.ends_with("/handoff")))
        .unwrap_or(false)
}

// Hold the helper after a valid FD transfer so cancellation must reap it during handoff.
fn handoff_helper() -> ! {
    use std::os::fd::FromRawFd;
    let channel = unsafe { std::os::unix::net::UnixDatagram::from_raw_fd(3) };
    let mut bytes = [0u8; 8192];
    let n = channel.recv(&mut bytes).unwrap();
    let request: serde_json::Value = serde_json::from_slice(&bytes[..n]).unwrap();
    let mut stream = UnixStream::connect(request["path"].as_str().unwrap()).unwrap();
    let mut iov = libc::iovec {
        iov_base: b"ok".as_ptr() as *mut _,
        iov_len: 2,
    };
    let mut control = [0usize; 8];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<i32>() as u32) } as usize;
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&msg);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<i32>() as u32) as usize;
        std::ptr::write(libc::CMSG_DATA(header).cast::<i32>(), stream.as_raw_fd());
        assert_eq!(libc::sendmsg(3, &msg, libc::MSG_NOSIGNAL), 2);
    }
    stream.write_all(&[42]).unwrap();
    loop {
        unsafe { libc::pause() };
    }
}
