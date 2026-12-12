use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The file beside fake `ip` and `nft` links that names which fake tools they are.
pub const TOOLS_FIXTURE: &str = "fake-tools";

/// Bounds an await that must finish but has no latency requirement. Each test binary runs its
/// tests on parallel threads beside other binaries, so a bound of a second or two fails under load.
pub const STEP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Leave a stream socket pathname that refuses connections even while another test forks.
pub fn stale_unix_socket(path: &Path) -> std::io::Result<()> {
    let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)?;
    socket.bind(&socket2::SockAddr::unix(path)?)
}

/// The stand-in executable in the calling test binary's Cargo profile directory. Cargo builds it
/// only when the run selects this package, as the workspace `cargo test` does.
pub fn binary() -> PathBuf {
    let test = std::env::current_exe().expect("test executable path");
    let path = test
        .parent()
        .and_then(Path::parent)
        .expect("Cargo profile directory")
        .join(env!("CARGO_PKG_NAME"));
    assert!(
        path.is_file(),
        "{} is missing; add `-p {}` to the cargo test run",
        path.display(),
        env!("CARGO_PKG_NAME")
    );
    path
}

/// Makes `ip` and `nft` in `directory` the `fixture` fake tools (`recovery`, `passthrough`,
/// `guard` or `creation`) that keep their state beside them. They are symlinks to the prebuilt
/// executable: a script written here could still be open for writing in a child another test
/// thread forks, and exec would fail with ETXTBSY.
pub fn install_network_tools(directory: &Path, fixture: &str) {
    std::fs::write(directory.join(TOOLS_FIXTURE), fixture).unwrap();
    for name in ["ip", "nft"] {
        let link = directory.join(name);
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(binary(), link).unwrap();
    }
}

/// Writes an executable from a child process, so no forking test thread ever holds it open for
/// writing: a sibling that inherited that descriptor would make the exec fail with ETXTBSY.
pub fn write_executable(path: &Path, content: &str, mode: u32) {
    let mut child = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod \"$2\" \"$1\"", "sh"])
        .arg(path)
        .arg(format!("{mode:o}"))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(content.as_bytes()).unwrap();
    drop(stdin);
    assert!(
        child.wait().unwrap().success(),
        "cannot write {}",
        path.display()
    );
}
