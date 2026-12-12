//! Case `cli`: the operator's CLI lifecycle over HTTPS (password login, secrets, a VM defined from
//! a TOML file, started and waited on for its exit code, logs, file copy, run history, delete) on
//! an offline Job guest that checks its own isolation and boot inputs.

use super::run::ensure;
use base64::Engine;
use firemage_test_host::{
    guest,
    session::{OPERATOR, PASSWORD, Session},
};
use serde_json::{Value, json};

const SCRIPT: &str = r#"set -eu
[ "$(ls /sys/class/net)" = lo ]
[ ! -e /sys/class/net/eth0 ]
[ ! -e /host ]
[ ! -e /workspace ]
[ "$(cat /firemage/output/userdata-result)" = userdata-ready ]
[ "$PLAIN_VALUE" = plain-value ]
cp /home/guest/payload.bin /firemage/output/payload.bin
printf '%s' "$PRIVATE_VALUE" > /firemage/output/environment-value
echo FIREMAGE_OFFLINE_SERIAL
printf 'offline-ok\n' > /firemage/output/result
"#;
const USERDATA: &str = r#"set -eu
[ "$(stat -c '%u:%g:%a' /home/guest/payload.bin)" = "1000:1001:640" ]
[ -n "$PRIVATE_VALUE" ]
printf 'userdata-ready\n' > /firemage/output/userdata-result
"#;

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    password_login(session)?;
    let secret = format!("guest-{}", std::process::id());
    let set = session.cli_with_input(
        &["secret", "set", "guest-test", "--stdin"],
        secret.as_bytes(),
    )?;
    firemage_test_host::process::ensure_success("firemage secret set", &set)?;
    let kernels = session.cli_json(&["kernel", "list"])?;
    ensure(kernels.to_string().contains("\"kernel\""), || {
        format!("the kernel directory's kernel is not listed: {kernels}")
    })?;
    let payload: Vec<u8> = (0..=255u8).chain(*b"\0runtime-input\xff").collect();
    let vm = create(session, &payload)?;
    let shown = session.cli_json(&["vm", "get", &vm])?;
    ensure(!shown.to_string().contains(&secret), || {
        "vm get exposed a resolved secret".into()
    })?;
    let started = session.cli(&[
        "vm",
        "start",
        &vm,
        "--wait",
        "--exit-code",
        "--timeout",
        "180",
    ])?;
    firemage_test_host::process::ensure_success("firemage vm start --wait --exit-code", &started)?;
    for (name, expected) in [
        ("exit-code", b"0\n".to_vec()),
        ("result", b"offline-ok\n".to_vec()),
        ("payload.bin", payload),
        ("environment-value", secret.into_bytes()),
        ("userdata-result", b"userdata-ready\n".to_vec()),
    ] {
        let actual = session.output(&vm, name)?;
        ensure(actual == expected, || format!("output {name}: {actual:?}"))?;
    }
    copied_file(session, &vm)?;
    logs(session, &vm)?;
    let runs = session.get(&format!("/v1/vms/{vm}/runs"))?;
    ensure(
        runs["runs"].as_array().is_some_and(|runs| runs.len() == 1)
            && runs["runs"][0]["exit_code"] == 0,
        || format!("one run with exit code 0 expected: {runs}"),
    )?;
    deleted(session, &vm)
}

// `login --password-stdin` saves a profile; `whoami` then authenticates from it, without a token.
fn password_login(session: &Session<'_>) -> anyhow::Result<()> {
    let profile = |arguments: &[&str], input: &[u8]| {
        let mut command = session.command();
        command
            .env("FIREMAGE_URL", session.base())
            .env("FIREMAGE_CA_CERT", &session.certificate)
            .args(arguments);
        firemage_test_host::process::output_with_input(
            &mut command,
            input,
            std::time::Duration::from_secs(60),
        )
    };
    let login = profile(
        &["login", "--username", OPERATOR, "--password-stdin"],
        PASSWORD.as_bytes(),
    )?;
    firemage_test_host::process::ensure_success("firemage login", &login)?;
    let whoami = profile(&["whoami"], b"")?;
    firemage_test_host::process::ensure_success("firemage whoami", &whoami)?;
    let me: Value = serde_json::from_slice(&whoami.stdout)?;
    ensure(me.to_string().contains(OPERATOR), || {
        format!("whoami: {me}")
    })
}

fn create(session: &Session<'_>, payload: &[u8]) -> anyhow::Result<String> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(payload);
    let definition = guest::merged(
        guest::definition("offline-roundtrip", SCRIPT, &session.host.rootfs),
        json!({
            "kind": "job",
            "userdata": USERDATA,
            "environment": {"PLAIN_VALUE": "plain-value", "PRIVATE_VALUE": {"secret": "guest-test"}},
            "files": [
                {"path": "run.sh", "content": SCRIPT},
                {"path": "payload.bin", "content": encoded, "encoding": "base64",
                 "destination": "/home/guest/payload.bin", "uid": 1000, "gid": 1001, "mode": 0o640},
            ],
        }),
    );
    let file = session.directory.join("offline.toml");
    std::fs::write(&file, toml::to_string(&definition)?)?;
    let created = session.cli_json(&["vm", "create", "--file", &file.display().to_string()])?;
    let id = created["id"].as_str().map(str::to_owned);
    let id = id.ok_or_else(|| anyhow::anyhow!("vm create printed no id: {created}"))?;
    session.track_vm(&id);
    Ok(id)
}

fn copied_file(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    let copy = session.directory.join("copied-result");
    let path = copy.display().to_string();
    let output = session.cli(&["vm", "file", "cp", vm, "firemage/output/result", &path])?;
    firemage_test_host::process::ensure_success("firemage vm file cp", &output)?;
    let copied = std::fs::read(&copy)?;
    ensure(copied == b"offline-ok\n", || {
        format!("vm file cp wrote {copied:?}")
    })
}

// The serial stream carries the guest's console; the VMM's own log must not.
fn logs(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    for (stream, is_expected) in [("serial", true), ("firecracker", false)] {
        let output = session.cli(&["vm", "logs", vm, "--stream", stream])?;
        firemage_test_host::process::ensure_success("firemage vm logs", &output)?;
        let has = String::from_utf8_lossy(&output.stdout).contains("FIREMAGE_OFFLINE_SERIAL");
        ensure(has == is_expected, || {
            format!("{stream} log has the guest marker: {has}")
        })?;
    }
    Ok(())
}

fn deleted(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    let listed = session.cli_json(&["vm", "list"])?;
    ensure(listed.to_string().contains(vm), || {
        "vm list misses the VM".into()
    })?;
    let output = session.cli(&["vm", "delete", vm])?;
    firemage_test_host::process::ensure_success("firemage vm delete", &output)?;
    let listed = session.cli_json(&["vm", "list"])?;
    ensure(!listed.to_string().contains(vm), || {
        "vm delete left the VM listed".into()
    })?;
    ensure(!session.data.join("vms").join(vm).exists(), || {
        "vm delete left the guest directory".into()
    })
}
