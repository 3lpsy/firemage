//! Case `oci`: direct-mode quickstart (`init`, `doctor --strict`, `kernel upload`, OCI `vm create
//! --start`, `dispose`) followed by server-mode `manifest apply`, root-disk growth and persistent
//! volume preservation across stops and re-applies against a local HTTPS OCI registry.

use super::run::ensure;
use crate::servers::OciRegistry;
use firemage_test_host::{cleanup, process::ensure_success, session::Session, wait};
use serde_json::json;
use std::{path::Path, time::Duration};

const LONG: Duration = Duration::from_secs(180);
const INITIAL_ROOT_MIB: u64 = 128;
const GROWN_ROOT_MIB: u64 = 384;
const VOLUME_MIB: u64 = 64;
const GUEST_SCRIPT: &str = r#"set -eu
root_kb=$(df -k / | awk 'NR==2 {print $2}')
if [ -f /data/persisted ]; then
    printf 'OCI_BOOT_TWO:%s:%s:END\n' "$root_kb" "$(cat /data/persisted)"
else
    printf 'sentinel-v1\n' > /data/persisted
    sync
    printf 'OCI_BOOT_ONE:%s:END\n' "$root_kb"
fi
"#;

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    let registry = OciRegistry::from_tar_gz("library/alpine", "3", &session.host.alpine_tar)?;
    direct_quickstart(session, &registry)?;
    manifest_storage_lifecycle(session, &registry)?;
    ensure(!registry.requests()?.is_empty(), || {
        "local OCI registry served no requests".into()
    })
}

fn direct_quickstart(session: &Session<'_>, registry: &OciRegistry) -> anyhow::Result<()> {
    let ca_path = session.directory.join("oci-ca.pem");
    std::fs::write(&ca_path, registry.ca_pem())?;
    let dir = session.directory.join("direct");
    let cgroup = format!("{}-direct", session.cgroup_parent);
    let base = session.slot.ids.base;
    let firecracker = session.host.vmm.firecracker.display().to_string();
    let jailer = session.host.vmm.jailer.display().to_string();
    let cred_workers = format!("uid = {base}\ngid = {base}\nmax_workers_per_vm = 8\n");
    let ca_text = ca_path.display().to_string();
    let settings = [
        ("FIREMAGE_FIRECRACKER", firecracker.as_str()),
        ("FIREMAGE_JAILER", jailer.as_str()),
        ("FIREMAGE_OUTBOUND_PRIVATE_HOSTS", "127.0.0.1"),
        ("FIREMAGE_CREDENTIAL_WORKERS", cred_workers.as_str()),
        ("SSL_CERT_FILE", ca_text.as_str()),
    ];
    let result = run_quickstart_steps(session, registry, &dir, &cgroup, &settings);
    let dispose = dispose_direct(session, &dir, &cgroup, &settings);
    result?;
    dispose
}

fn run_quickstart_steps(
    session: &Session<'_>,
    registry: &OciRegistry,
    dir: &Path,
    cgroup: &str,
    settings: &[(&str, &str)],
) -> anyhow::Result<()> {
    let base = session.slot.ids.base.to_string();
    let count = session.slot.ids.count.to_string();
    let kernel = session.host.kernel.display().to_string();
    let image = registry.reference();
    let run = |label, args: &[&str]| -> anyhow::Result<std::process::Output> {
        let output = session.direct(dir, settings, args, None)?;
        ensure_success(label, &output)?;
        Ok(output)
    };
    let init_args = [
        "--jailer-uid-base",
        &base,
        "--jailer-uid-count",
        &count,
        "--jailer-cgroup-parent",
        cgroup,
        "init",
    ];
    run("firemage direct init", &init_args)?;
    run("firemage direct doctor --strict", &["doctor", "--strict"])?;
    run(
        "firemage direct kernel upload",
        &[
            "kernel", "upload", &kernel, "--name", "linux", "--alias", "linux",
        ],
    )?;
    let cmd = r#"["/bin/sh","-c","echo FIREMAGE_QUICKSTART_OK"]"#;
    let create_args = [
        "vm",
        "create",
        "--name",
        "hello",
        "--kernel",
        "linux",
        "--image",
        &image,
        "--size-mib",
        "256",
        "--command",
        cmd,
        "--start",
    ];
    let created = run("firemage direct vm create --start", &create_args)?;
    let stdout = String::from_utf8_lossy(&created.stdout);
    ensure(stdout.contains("FIREMAGE_QUICKSTART_OK"), || {
        format!("direct quickstart missed guest marker: {stdout}")
    })
}

fn dispose_direct(
    session: &Session<'_>,
    dir: &Path,
    cgroup: &str,
    settings: &[(&str, &str)],
) -> anyhow::Result<()> {
    if dir.exists() {
        let output = session.direct(dir, settings, &["dispose", "--yes", "--force"], None)?;
        ensure_success("firemage direct dispose", &output)?;
    }
    ensure(!dir.exists(), || {
        format!("direct dispose left {}", dir.display())
    })?;
    cleanup::remove_cgroup(cgroup)
}

fn manifest_storage_lifecycle(session: &Session<'_>, registry: &OciRegistry) -> anyhow::Result<()> {
    let manifest_dir = session.directory.join("manifest");
    std::fs::create_dir(&manifest_dir)?;
    std::fs::write(manifest_dir.join("oci-ca.pem"), registry.ca_pem())?;
    std::fs::copy(&session.host.kernel, manifest_dir.join("vmlinux"))?;
    let manifest_path = manifest_dir.join("manifest.toml");
    let manifest_arg = manifest_path.display().to_string();
    let image = registry.reference();
    std::fs::write(&manifest_path, manifest_toml(&image, INITIAL_ROOT_MIB)?)?;
    let apply = || session.cli_json(&["manifest", "apply", &manifest_arg, "--no-run"]);
    let first = apply()?;
    ensure(first["vms"][0]["action"] == "created", || {
        format!("first apply: {first}")
    })?;
    let vm = first["vms"][0]["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("manifest apply returned no VM id: {first}"))?;
    session.track_vm(&vm);
    ensure(session.action(&vm, "start")?["state"] == "running", || {
        "first OCI persistent start".into()
    })?;
    let initial_kb = wait::until("OCI_BOOT_ONE on console", LONG, || {
        Ok(parse_boot_one(&session.console(&vm)?))
    })?;
    ensure((80_000..=160_000).contains(&initial_kb), || {
        format!("unexpected initial root size {initial_kb} KiB")
    })?;
    verify_volume(session, &vm)?;
    session.action(&vm, "stop")?;
    session.wait_state(&vm, "stopped", LONG)?;
    // Reapplying the unchanged manifest converges without rewriting the VM or touching volumes.
    let second = apply()?;
    ensure(second["vms"][0]["action"] == "unchanged", || {
        format!("idempotent re-apply: {second}")
    })?;
    // Raising only `size_mib` while stopped schedules in-place ext4 growth on the next cold boot.
    std::fs::write(&manifest_path, manifest_toml(&image, GROWN_ROOT_MIB)?)?;
    let third = apply()?;
    ensure(third["vms"][0]["action"] == "updated", || {
        format!("root-growth apply: {third}")
    })?;
    ensure(session.action(&vm, "start")?["state"] == "running", || {
        "grown OCI persistent start".into()
    })?;
    let (grown_kb, state) = wait::until("OCI_BOOT_TWO on console", LONG, || {
        Ok(parse_boot_two(&session.console(&vm)?))
    })?;
    ensure(state == "sentinel-v1", || {
        format!("persistent volume sentinel lost: {state:?}")
    })?;
    ensure(grown_kb >= initial_kb + 200_000, || {
        format!("root disk did not grow: initial={initial_kb} KiB grown={grown_kb} KiB")
    })?;
    session.action(&vm, "stop")?;
    session.wait_state(&vm, "stopped", LONG)?;
    Ok(())
}

fn verify_volume(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    let volumes = session.cli_json(&["vm", "volume", "list", vm])?;
    let expected = VOLUME_MIB * 1024 * 1024;
    let found = volumes.as_array().is_some_and(|list| {
        list.iter().any(|v| {
            v["name"] == "data"
                && v["size_mib"] == VOLUME_MIB
                && v["guest_path"] == "/data"
                && v["disk"]["capacity_bytes"] == expected
        })
    });
    ensure(found, || {
        format!("vm volume list missed data volume: {volumes}")
    })
}

pub fn manifest_toml(image: &str, size_mib: u64) -> anyhow::Result<String> {
    let document = json!({
        "version": 1,
        "kernels": [{"name": "linux", "alias": "linux", "file": "vmlinux"}],
        "secrets": [{"name": "registry-ca", "file": "oci-ca.pem"}],
        "vms": [{
            "config": {
                "version": 1,
                "kernel_alias": "linux",
                "vm": {
                    "name": "oci-storage", "kind": "persistent", "memory_mib": 128,
                    "rootfs": {
                        "kind": "oci", "image": image, "size_mib": size_mib,
                        "connection": {"route": {"mode": "direct"}},
                        "registry": {"ca_secret": "registry-ca"}
                    },
                    "volumes": [{"name": "data", "size_mib": VOLUME_MIB, "guest_path": "/data"}],
                    "workload": {"command": ["/bin/sh", "-c", GUEST_SCRIPT]}
                }
            }
        }]
    });
    Ok(toml::to_string(&document)?)
}

pub fn parse_boot_one(console: &str) -> Option<u64> {
    console.lines().rev().find_map(|line| {
        line.trim()
            .strip_prefix("OCI_BOOT_ONE:")?
            .strip_suffix(":END")?
            .trim()
            .parse()
            .ok()
    })
}

pub fn parse_boot_two(console: &str) -> Option<(u64, String)> {
    console.lines().rev().find_map(|line| {
        let (kb, state) = line
            .trim()
            .strip_prefix("OCI_BOOT_TWO:")?
            .strip_suffix(":END")?
            .split_once(':')?;
        Some((kb.trim().parse().ok()?, state.trim().to_owned()))
    })
}
