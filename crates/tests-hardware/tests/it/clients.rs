use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

struct Processes(Vec<Child>);
impl Drop for Processes {
    fn drop(&mut self) {
        for process in self.0.iter_mut().rev() {
            let _ = process.kill();
            let _ = process.wait();
        }
    }
}

async fn ready(path: &Path, process: &mut Child) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !path.exists() {
            ensure!(
                process.try_wait()?.is_none(),
                "fixture process exited before readiness"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

async fn control(path: &Path, value: Value) -> Result<Value> {
    let mut stream = UnixStream::connect(path).await?;
    stream.write_all(format!("{value}\n").as_bytes()).await?;
    let mut result = String::new();
    tokio::time::timeout(
        Duration::from_secs(5),
        BufReader::new(stream).read_line(&mut result),
    )
    .await??;
    let result: Value = serde_json::from_str(&result)?;
    ensure!(
        result.get("error").is_none(),
        "fixture command failed: {result}"
    );
    Ok(result)
}

async fn probe(address: &str, arguments: &[&str]) -> Result<Value> {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_firemage-test-ble"));
    command
        .env("DBUS_SYSTEM_BUS_ADDRESS", address)
        .args(arguments)
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(25), command.output()).await??;
    ensure!(
        output.status.success(),
        "pinned client failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).context("invalid probe JSON")
}

// Wrap dbus-daemon with a synthetic /etc/passwd when the test UID has no host entry.
fn dbus_daemon_command(directory: &std::path::Path, config: &std::path::Path) -> Result<Command> {
    use std::os::unix::fs::MetadataExt;
    let daemon = std::env::var_os("FIREMAGE_TEST_DBUS_DAEMON")
        .unwrap_or_else(|| "/usr/bin/dbus-daemon".into());
    let meta = std::fs::metadata("/proc/self")?;
    let (uid, gid) = (meta.uid(), meta.gid());
    let config_arg = format!("--config-file={}", config.display());
    let uid_text = uid.to_string();
    let has_passwd = std::fs::read_to_string("/etc/passwd").is_ok_and(|text| {
        text.lines()
            .any(|line| line.split(':').nth(2) == Some(uid_text.as_str()))
    });
    if has_passwd {
        let mut command = Command::new(daemon);
        command.args(["--nofork", "--nopidfile", &config_arg]);
        return Ok(command);
    }
    let passwd = directory.join("passwd");
    let group = directory.join("group");
    std::fs::write(
        &passwd,
        format!("root:x:0:0:root:/root:/bin/sh\ntest:x:{uid}:{gid}:test:/:/nonexistent\n"),
    )?;
    std::fs::write(&group, format!("root:x:0:\ntest:x:{gid}:\n"))?;
    let mut command = Command::new("/usr/bin/bwrap");
    command
        .args([
            "--unshare-user",
            "--ro-bind",
            "/",
            "/",
            "--tmpfs",
            "/tmp",
            "--dev",
            "/dev",
        ])
        .arg("--bind")
        .arg(directory)
        .arg(directory)
        .arg("--ro-bind")
        .arg(&passwd)
        .arg("/etc/passwd")
        .arg("--ro-bind")
        .arg(&group)
        .arg("/etc/group")
        .arg("--")
        .arg(daemon)
        .args(["--nofork", "--nopidfile", &config_arg]);
    Ok(command)
}

#[tokio::test]
async fn pinned_client_negotiates_anonymous_auth_through_production_edge() -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let directory = tempfile::tempdir()?;
    let socket = directory.path().join("bus");
    let control_path = directory.path().join("control");
    let config = directory.path().join("bus.conf");
    let uid = std::fs::metadata("/proc/self")?.uid();
    let text = firemage_hardware_bluetooth::private_bus_config(uid.max(1))?
        .replace("/bus/socket", socket.to_str().unwrap())
        .replace(
            &format!("policy user=\"{}\"", uid.max(1)),
            &format!("policy user=\"{uid}\""),
        );
    std::fs::write(&config, text)?;
    let mut processes = Processes(vec![
        dbus_daemon_command(directory.path(), &config)?
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?,
    ]);
    ready(&socket, &mut processes.0[0]).await?;
    processes.0.push(
        Command::new(env!("CARGO_BIN_EXE_firemage-test-bluez"))
            .args([
                "--bus-address",
                &format!("unix:path={}", socket.display()),
                "--control",
            ])
            .arg(&control_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?,
    );
    ready(&control_path, &mut processes.0[1]).await?;
    let owner = control(&control_path, json!({"op":"status"})).await?["owner"]
        .as_str()
        .context("missing BlueZ owner")?
        .to_owned();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("tcp:host=127.0.0.1,port={}", listener.local_addr()?.port());
    let private = UnixStream::connect(&socket).await?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let stop = cancel.clone();
    let edge = tokio::spawn(async move {
        let (guest, _) = tokio::select! {
            _ = stop.cancelled() => return Ok((0, 0)),
            incoming = listener.accept() => incoming?,
        };
        firemage_hardware_bluetooth::serve_edge(guest, private, &owner, stop).await
    });
    let result = probe(
        &address,
        &["scan", "--expect", "AA:BB:CC:DD:EE:01,AA:BB:CC:DD:EE:02"],
    )
    .await;
    cancel.cancel();
    let edge_result = edge.await?;
    if let (Err(_), Err(error)) = (&result, &edge_result) {
        eprintln!("production edge: {error:#}");
    }
    let scan = result?;
    assert_eq!(scan["devices"].as_array().unwrap().len(), 2);
    Ok(())
}

#[tokio::test]
async fn actual_pinned_client_discovers_and_exercises_both_fixture_devices() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let socket = directory.path().join("bus");
    let control_path = directory.path().join("control");
    let config = directory.path().join("bus.conf");
    std::fs::write(
        &config,
        format!(
            "<busconfig><type>session</type><listen>unix:path={}</listen><auth>EXTERNAL</auth><policy context=\"default\"><allow user=\"*\"/><allow own=\"*\"/><allow send_destination=\"*\"/><allow receive_sender=\"*\"/></policy></busconfig>",
            socket.display()
        ),
    )?;
    let mut processes = Processes(vec![
        dbus_daemon_command(directory.path(), &config)?
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?,
    ]);
    ready(&socket, &mut processes.0[0]).await?;
    let address = format!("unix:path={}", socket.display());
    processes.0.push(
        Command::new(env!("CARGO_BIN_EXE_firemage-test-bluez"))
            .args(["--bus-address", &address, "--control"])
            .arg(&control_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?,
    );
    ready(&control_path, &mut processes.0[1]).await?;
    let initial = control(&control_path, json!({"op":"status"})).await?;
    assert_eq!(initial["visible"], json!([false, false]));
    assert_eq!(initial["counters"], json!({}));
    let scan = probe(
        &address,
        &["scan", "--expect", "AA:BB:CC:DD:EE:01,AA:BB:CC:DD:EE:02"],
    )
    .await?;
    assert_eq!(scan["devices"].as_array().unwrap().len(), 2);
    for (mac, expected) in [("AA:BB:CC:DD:EE:01", "2a"), ("AA:BB:CC:DD:EE:02", "2b")] {
        let result = probe(
            &address,
            &["exercise", "--address", mac, "--expect-read", expected],
        )
        .await?;
        assert_eq!(result["notification"], json!([0x31, 0x41, 0x59]));
    }
    let used = control(&control_path, json!({"op":"status"})).await?;
    for device in 1..=2 {
        assert_eq!(used["counters"][format!("{device}.StartNotify")], 1);
        assert_eq!(used["counters"][format!("{device}.StopNotify")], 1);
        assert!(
            used["counters"]
                .get(format!("{device}.AcquireNotify"))
                .is_none()
        );
        assert!(
            used["counters"]
                .get(format!("{device}.AcquireWrite"))
                .is_none()
        );
        assert!(used["counters"].get(format!("{device}.Pair")).is_none());
    }
    let removed = control(&control_path, json!({"op":"remove","device":2})).await?;
    assert_eq!(removed["visible"], json!([true, false]));
    let recreated = control(&control_path, json!({"op":"recreate","device":2})).await?;
    assert_eq!(recreated["visible"], json!([true, true]));
    let restarted = control(&control_path, json!({"op":"restart-owner"})).await?;
    assert_ne!(used["owner"], restarted["owner"]);
    assert_eq!(restarted["visible"], json!([true, true]));
    assert_eq!(restarted["epoch"], 2);
    assert_eq!(used["counters"], restarted["counters"]);
    probe(
        &address,
        &[
            "exercise",
            "--address",
            "AA:BB:CC:DD:EE:02",
            "--expect-read",
            "314159",
        ],
    )
    .await?;
    let catalog = probe(&address, &["catalog", "--address", "AA:BB:CC:DD:EE:01"]).await?;
    assert_eq!(catalog["connected"], false);
    let unchecked = tokio::process::Command::new(env!("CARGO_BIN_EXE_firemage-test-ble"))
        .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
        .args(["gatt-denied", "--address", "AA:BB:CC:DD:EE:01"])
        .output()
        .await?;
    assert!(
        !unchecked.status.success(),
        "denial oracle accepted unrestricted fake BlueZ"
    );
    assert!(String::from_utf8_lossy(&unchecked.stderr).contains("explicit denial"));
    control(
        &control_path,
        json!({"op":"connected","device":1,"connected":false}),
    )
    .await?;
    late_reply(
        &address,
        &control_path,
        catalog["characteristic"].as_str().unwrap(),
    )
    .await?;
    let mut deadline = tokio::process::Command::new(env!("CARGO_BIN_EXE_firemage-test-ble"));
    deadline
        .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
        .args(["--timeout", "1", "scan", "--milliseconds", "10000"])
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(5), deadline.output()).await??;
    assert_eq!(
        output.status.code(),
        Some(1),
        "cooperative cancellation must precede the hard process guard"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("deadline has elapsed"));
    Ok(())
}

async fn late_reply(address: &str, control_path: &Path, characteristic: &str) -> Result<()> {
    let state = control(
        control_path,
        json!({"op":"delay","device":1,"milliseconds":500}),
    )
    .await?;
    let baseline = state["counters"]["1.ReadValue"].as_u64().unwrap_or(0);
    let owner = state["owner"].as_str().unwrap().to_owned();
    let connection = zbus::connection::Builder::address(address)?.build().await?;
    let path = characteristic.to_owned();
    let pending = tokio::spawn(async move {
        connection
            .call_method(
                Some(owner.as_str()),
                path.as_str(),
                Some("org.bluez.GattCharacteristic1"),
                "ReadValue",
                &(std::collections::HashMap::<
                    String,
                    zbus::zvariant::OwnedValue,
                >::new(),),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if control(control_path, json!({"op":"status"})).await?["counters"]["1.ReadValue"]
                .as_u64()
                .unwrap_or(0)
                > baseline
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let replaced = control(control_path, json!({"op":"replace-owner"})).await?;
    assert_ne!(replaced["owner"], state["owner"]);
    let reply = tokio::time::timeout(Duration::from_secs(3), pending).await???;
    let value: Vec<u8> = reply.body().deserialize()?;
    assert!(
        !value.is_empty(),
        "old owner did not deliver the fixture's delayed reply"
    );
    Ok(())
}
