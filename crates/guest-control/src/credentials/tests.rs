#![allow(unsafe_code)]
use firemage_guest_control_protocol::{CredentialProjection, CredentialProjections};
use std::{
    io::Read,
    os::unix::{fs::MetadataExt, net::UnixStream},
    process::{Command, Stdio},
};

#[test]
fn projected_git_configuration_signs_and_revocation_removes_sockets() {
    if unsafe { libc::geteuid() } != 0 {
        let executable = std::env::current_exe().unwrap();
        let mut command = Command::new("bwrap");
        command.args([
            "--unshare-user",
            "--uid",
            "0",
            "--gid",
            "0",
            "--tmpfs",
            "/",
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind",
            "/etc",
            "/etc",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--dir",
            "/run",
            "--tmpfs",
            "/tmp",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--setenv",
            "HOME",
            "/tmp",
        ]);
        for directory in ["/bin", "/lib", "/lib64"] {
            if std::path::Path::new(directory).exists() {
                command.args(["--ro-bind", directory, directory]);
            }
        }
        let output = command
            .arg("--ro-bind")
            .arg(executable.parent().unwrap())
            .arg(executable.parent().unwrap())
            .args(["--chdir", "/tmp", "--"])
            .arg(&executable)
            .args([
                "--exact",
                "credentials::tests::projected_git_configuration_signs_and_revocation_removes_sockets",
                "--nocapture",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let key = directory.path().join("key");
    run(Command::new("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&key));
    let socket = directory.path().join("backend.sock");
    let agent = Command::new("/usr/bin/ssh-agent")
        .args(["-D", "-a"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _agent = Child(agent);
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    run(Command::new("/usr/bin/ssh-add")
        .arg(&key)
        .env("SSH_AUTH_SOCK", &socket));
    let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
    std::fs::remove_file(&key).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let binding = uuid::Uuid::new_v4();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let mut client = client.unwrap();
            let socket = socket.clone();
            std::thread::spawn(move || {
                let mut id = [0; 16];
                client.read_exact(&mut id).unwrap();
                assert_eq!(&id, binding.as_bytes());
                let mut agent = UnixStream::connect(socket).unwrap();
                let mut reverse_agent = agent.try_clone().unwrap();
                let mut reverse_client = client.try_clone().unwrap();
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut reverse_agent, &mut reverse_client);
                });
                let _ = std::io::copy(&mut client, &mut agent);
            });
        }
    });
    let mut projections = CredentialProjections {
        gateway: "127.0.0.1".parse().unwrap(),
        broker_port: port,
        bindings: vec![CredentialProjection {
            binding,
            alias: "signing".into(),
            user: "root".into(),
            public_key: public.clone(),
            certificate: None,
            known_hosts: String::new(),
            host: None,
            ssh_transport: None,
            port: 22,
            remote_user: None,
            require_host_bound: true,
            configure_git: true,
        }],
    };
    let global = super::replace(&projections).unwrap().unwrap();
    let base = "/run/firemage/credentials/signing";
    assert_eq!(
        std::fs::metadata(format!("{base}/agent.sock"))
            .unwrap()
            .mode()
            & 0o777,
        0o600
    );
    let repository = directory.path().join("repo");
    std::fs::create_dir(&repository).unwrap();
    let git = |args: &[&str]| {
        let mut command = Command::new("/usr/bin/git");
        command
            .args(args)
            .current_dir(&repository)
            .env_remove("SSH_AUTH_SOCK")
            .env("GIT_CONFIG_GLOBAL", &global)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.test")
            .env("GIT_COMMITTER_NAME", "Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.test");
        command
    };
    run(&mut git(&["init", "-q"]));
    run(&mut git(&["commit", "--allow-empty", "-qm", "signed"]));
    run(&mut git(&["tag", "-sm", "signed tag", "v1"]));
    let allowed = directory.path().join("allowed");
    std::fs::write(&allowed, format!("fixture@example.test {public}")).unwrap();
    run(&mut git(&[
        "-c",
        &format!("gpg.ssh.allowedSignersFile={}", allowed.display()),
        "verify-commit",
        "HEAD",
    ]));
    run(&mut git(&[
        "-c",
        &format!("gpg.ssh.allowedSignersFile={}", allowed.display()),
        "verify-tag",
        "v1",
    ]));
    projections.bindings.clear();
    assert_eq!(super::replace(&projections).unwrap(), None);
    assert!(!std::path::Path::new(base).exists());
}
fn run(command: &mut Command) {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
