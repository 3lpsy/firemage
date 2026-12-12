//! Direct catalog and failed-run lifecycle with a VMM that exits before guest control.
//! Needs `mkfs.ext4` (seed disk). Output collection needs `debugfs` and is skipped without it.
use std::{path::Path, process::Command};

/// True when bubblewrap accepts the reader's own flags; CI containers often cannot disable
/// nested user namespaces because /proc is read-only.
fn is_sandbox_usable() -> bool {
    std::process::Command::new("bwrap")
        .args([
            "--unshare-user",
            "--unshare-pid",
            "--unshare-net",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup",
            "--uid",
            "65534",
            "--gid",
            "65534",
            "--cap-drop",
            "ALL",
            "--disable-userns",
            "--new-session",
            "--die-with-parent",
            "--clearenv",
            "--ro-bind",
            "/",
            "/",
            "--remount-ro",
            "/",
            "--",
            "/bin/true",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
fn is_on_path(name: &str) -> bool {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .any(|dir| dir.join(name).is_file())
}
fn firemage(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_firemage"))
        .args(args)
        .env_remove("FIREMAGE_DATA_DIR")
        .env_remove("FIREMAGE_CONFIG")
        .output()
        .unwrap()
}
fn ok(args: &[&str]) -> String {
    let output = firemage(args);
    assert!(
        output.status.success(),
        "{args:?} failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}
fn json(args: &[&str]) -> serde_json::Value {
    serde_json::from_str(&ok(args)).unwrap()
}
fn code(args: &[&str]) -> (i32, String) {
    let output = firemage(args);
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn direct_init_apply_run_twice_and_dispose() {
    if !is_on_path("mkfs.ext4") {
        eprintln!("skipping: mkfs.ext4 not found");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let data_str = data.to_str().unwrap();
    // The CLI preflight trusts only a root-owned VMM path, so root-owned env runs the fixture.
    let vmm = format!("{},vmm-oneshot", firemage_test_support::binary().display());
    let direct = |args: &[&str]| -> Vec<String> {
        ["direct", "-d", data_str]
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect()
    };
    let init = direct(&[
        "--firecracker",
        "/usr/bin/env",
        "--firecracker-args",
        &vmm,
        "--allow-trusted-vms=true",
        "init",
    ]);
    let init: Vec<&str> = init.iter().map(String::as_str).collect();
    ok(&init);
    assert!(data.join("firemage.toml").is_file() && data.join("secrets.key").is_file());
    assert!(
        !firemage(&init).status.success(),
        "init refuses to overwrite"
    );
    let mut forced = init.clone();
    forced.push("--force");
    ok(&forced);
    // Doctor reads the directory without its lock and always prints JSON; host rows vary.
    let doctor = direct(&["doctor", "--json"]);
    let output = firemage(&doctor.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(matches!(output.status.code(), Some(0 | 1)), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let row = |id: &str| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == id)
            .unwrap()["status"]
            .clone()
    };
    assert_eq!((row("config"), row("listen")), ("ok".into(), "skip".into()));

    // Build the manifest with the CLI.
    let workspace = root.path().join("m");
    for sub in ["kernels", "inputs", "vms"] {
        std::fs::create_dir_all(workspace.join(sub)).unwrap();
    }
    let manifest = workspace.join("manifest.toml");
    let manifest_str = manifest.to_str().unwrap();
    std::fs::write(workspace.join("kernels/vmlinux"), b"\x7fELF kernel").unwrap();
    std::fs::write(workspace.join("inputs/source.txt"), b"source").unwrap();
    std::fs::write(
        workspace.join("vms/job.toml"),
        r#"version = 1
kernel_alias = "linux"
[[attachments]]
alias = "source"
destination = "/opt/source.txt"
uid = 0
gid = 0
mode = 420
[vm]
name = "job"
kind = "job"
guest_agent = true
security = { mode = "trusted" }
rootfs = { kind = "oci", image = "example.invalid/runner:stable", size_mib = 128, connection = { route = { mode = "direct" } } }
"#,
    )
    .unwrap();
    ok(&["manifest", "init", "-f", manifest_str]);
    ok(&[
        "manifest",
        "add",
        "-f",
        manifest_str,
        "kernel",
        "--name",
        "vmlinux",
        "--alias",
        "linux",
        "--path",
        workspace.join("kernels/vmlinux").to_str().unwrap(),
    ]);
    ok(&[
        "manifest",
        "add",
        "-f",
        manifest_str,
        "asset",
        "--alias",
        "source",
        "--path",
        workspace.join("inputs/source.txt").to_str().unwrap(),
    ]);
    // Outputs go through the bubblewrap-isolated debugfs reader; both must work here.
    let has_debugfs = is_on_path("debugfs") && is_sandbox_usable();
    if !has_debugfs {
        eprintln!("skipping output assertions: debugfs or a usable bwrap sandbox not found");
    }
    let job_doc = workspace.join("vms/job.toml");
    let mut add_vm = vec![
        "manifest",
        "add",
        "-f",
        manifest_str,
        "vm",
        job_doc.to_str().unwrap(),
    ];
    if has_debugfs {
        add_vm.extend(["--optional-output", "firemage/output/result"]);
    }
    ok(&add_vm);
    ok(&["manifest", "validate", manifest_str]);
    assert!(
        !firemage(&["manifest", "remove", "-f", manifest_str, "vms", "nope"])
            .status
            .success()
    );

    // Apply twice: the second pass changes nothing.
    for _ in 0..2 {
        let apply = direct(&["apply", manifest_str, "--no-run"]);
        ok(&apply.iter().map(String::as_str).collect::<Vec<_>>());
        let kernels = json(
            &direct(&["kernel", "list"])
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        assert_eq!(kernels.as_array().unwrap().len(), 1);
        assert_eq!(kernels[0]["name"], "vmlinux");
        assert_eq!(kernels[0]["alias"], "linux");
        let assets = json(
            &direct(&["asset", "list"])
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        assert_eq!(assets.as_array().unwrap().len(), 1);
        assert_eq!(assets[0]["alias"], "source");
        let vms = json(
            &direct(&["vm", "list"])
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        assert_eq!(vms.as_array().unwrap().len(), 1);
        assert_eq!(vms[0]["spec"]["name"], "job");
    }
    let vms = json(
        &direct(&["vm", "list"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    let id = vms[0]["id"].as_str().unwrap().to_owned();
    let vm_dir = data.join("vms").join(&id);
    std::fs::create_dir_all(&vm_dir).unwrap();
    if has_debugfs {
        // A real (empty) ext4 image, so the outputs reader parses a filesystem.
        let disk = vm_dir.join("rootfs.ext4");
        std::fs::File::create(&disk)
            .unwrap()
            .set_len(16 << 20)
            .unwrap();
        let status = std::process::Command::new("mkfs.ext4")
            .args(["-q", "-F"])
            .arg(&disk)
            .status()
            .unwrap();
        assert!(status.success(), "mkfs.ext4 failed");
    } else {
        std::fs::write(vm_dir.join("rootfs.ext4"), b"root disk").unwrap();
    }

    // The fake prepared disk advertises managed init so the boot reaches guest control.
    std::fs::write(vm_dir.join("oci-init-version"), b"5\n").unwrap();

    // Early VMM death fails boot; both attempts retain distinct run records and disks.
    let mut start = direct(&["vm", "start", &id]);
    if has_debugfs {
        start.extend([
            "--optional-output".to_owned(),
            "firemage/output/result".to_owned(),
        ]);
    }
    let (status, stderr) = code(&start.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(status, 1, "{stderr}");
    assert!(
        stderr.contains("guest process exited before mount control became ready"),
        "{stderr}"
    );
    let runs = json(
        &direct(&["vm", "run", "list", &id])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    let mut second = start.clone();
    second.extend(["--env".to_owned(), "X=1".to_owned()]);
    let (status, stderr) = code(&second.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(status, 1, "{stderr}");
    assert!(
        stderr.contains("guest process exited before mount control became ready"),
        "{stderr}"
    );
    let runs = json(
        &direct(&["vm", "run", "list", &id])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    let runs = runs["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    for run in runs {
        assert_eq!(run["state"], "failed", "{run}");
        assert!(run["finished_at"].is_number(), "{run}");
        assert!(
            run["error"]
                .as_str()
                .unwrap()
                .contains("guest process exited before mount control became ready"),
            "{run}"
        );
    }
    assert_eq!(
        (runs[0]["number"].as_u64(), runs[1]["number"].as_u64()),
        (Some(2), Some(1))
    );
    assert_ne!(runs[0]["id"], runs[1]["id"]);
    assert_eq!(runs[0]["overrides"]["environment"]["X"], "1");
    assert!(runs[1]["overrides"].is_null());
    let run_dir = |run: &serde_json::Value| vm_dir.join("runs").join(run["id"].as_str().unwrap());
    assert!(
        run_dir(&runs[0]).join("disk.ext4").is_file()
            && run_dir(&runs[1]).join("disk.ext4").is_file()
    );
    if has_debugfs {
        // Failed startup retains run disks but never collects outputs from an unbooted guest.
        assert!(!data.join("outputs/job").exists());
    }
    let logs = json(
        &direct(&["vm", "logs", &id, "--run", runs[1]["id"].as_str().unwrap()])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(logs["stream"], "serial");
    // Network monitoring verbs run in-process: an unmonitored Job answers with empty
    // history, --monitor is validated before anything starts, and the clears are recorded.
    let summary = json(
        &direct(&["vm", "network", "summary", &id])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(summary["enabled"], false);
    assert_eq!(summary["rows"], 0);
    let events = json(
        &direct(&[
            "vm",
            "network",
            "events",
            &id,
            "--kind",
            "http",
            "--verdict",
            "denied",
        ])
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>(),
    );
    assert!(events["events"].as_array().unwrap().is_empty());
    let (status, stderr) = code(
        &direct(&["vm", "network", "events", &id, "--verdict", "maybe"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert!(
        status != 0 && stderr.contains("unknown verdict"),
        "{stderr}"
    );
    let mut monitored = start.clone();
    monitored.extend(["--monitor".to_owned(), "metadata".to_owned()]);
    let (status, stderr) = code(&monitored.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(
        status != 0 && stderr.contains("network monitoring requires"),
        "{stderr}"
    );
    let (status, stderr) = code(
        &direct(&["vm", "network", "pcap", &id, "-o", "never.pcap"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert!(
        status != 0 && stderr.contains("no packet capture"),
        "{stderr}"
    );
    let cleared = json(
        &direct(&["vm", "network", "clear", &id, "--yes"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(cleared["deleted"], 0);
    let cleared = json(
        &direct(&["network", "clear-events", "--yes"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(cleared["deleted"], 0);
    let activity = json(
        &direct(&["activity"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    let clears = activity
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["action"] == "network.clear")
        .count();
    assert_eq!(clears, 2, "{activity}");
    let first = runs[1]["id"].as_str().unwrap().to_owned();
    ok(&direct(&["vm", "run", "delete", &id, &first])
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>());
    assert!(!run_dir(&runs[1]).exists() && run_dir(&runs[0]).exists());

    // Export round-trips the catalog into a manifest.
    let export = root.path().join("export");
    ok(&[
        "manifest",
        "export",
        "-d",
        data_str,
        "-o",
        export.to_str().unwrap(),
    ]);
    assert!(export.join("kernels/vmlinux").is_file() && export.join("vms/job.toml").is_file());
    ok(&[
        "manifest",
        "validate",
        export.join("manifest.toml").to_str().unwrap(),
    ]);

    // A held lock keeps every other direct process out.
    let lock = std::fs::OpenOptions::new()
        .append(true)
        .open(data.join("server.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let (status, stderr) = code(
        &direct(&["vm", "list"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_ne!(status, 0);
    assert!(stderr.contains("another Firemage process"), "{stderr}");
    let (status, stderr) = code(
        &direct(&["dispose", "--yes"])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_ne!(status, 0);
    assert!(stderr.contains("in use"), "{stderr}");
    drop(lock);

    ok(&direct(&["dispose", "--yes"])
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>());
    assert!(!data.exists());
    ok(&direct(&["dispose", "--yes"])
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>());
    assert!(
        !firemage(&["direct", "-d", data_str, "vm", "list"])
            .status
            .success(),
        "no init, no dir"
    );
    assert!(Path::new(manifest_str).is_file());
}
