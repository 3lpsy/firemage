use anyhow::Context;
use firemage_firecracker::{Firecracker, minor_release};
use firemage_wire::{IsolationMode, SnapshotManifest, VmSpec};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn ensure_target(manifest: &SnapshotManifest, target: &VmSpec) -> anyhow::Result<()> {
    target.validate()?;
    firemage_errors::ensure_state!(
        target.security.mode == IsolationMode::Jailed && target.socket.is_none(),
        "snapshot restore requires a managed jailed VM"
    );
    firemage_errors::ensure_state!(
        manifest.architecture == std::env::consts::ARCH,
        "snapshot architecture differs from this host"
    );
    let source = &manifest.spec;
    if let Some(firemage_wire::Asset::Oci { size_mib, .. }) = &target.rootfs {
        let capacity = size_mib
            .checked_mul(1024 * 1024)
            .context("root disk size overflow")?;
        let saved = manifest
            .files
            .get("rootfs.ext4")
            .context("snapshot root disk is missing")?;
        firemage_errors::ensure_state!(
            saved.size_bytes <= capacity,
            "snapshot root disk exceeds target root size; increase the target size before restoring"
        );
    }
    firemage_errors::ensure_state!(
        source.mounts.is_empty() || manifest.files.contains_key("mounts-frozen"),
        "mounted snapshot lacks the workload-freeze contract"
    );
    firemage_errors::ensure_state!(
        source.web_terminal.is_some() == target.web_terminal.is_some(),
        "snapshot Web Terminal capability differs from target VM"
    );
    firemage_wire::ensure_same_terminal_limits(
        source.web_terminal.as_ref(),
        target.web_terminal.as_ref(),
    )?;
    // The restored guest runs its main process with or without the PTY it booted with.
    firemage_errors::ensure_state!(
        firemage_wire::main_config(source) == firemage_wire::main_config(target),
        "workload.tty settings changed since this snapshot; restore them to restore it"
    );
    firemage_errors::ensure_state!(
        source.mounts.len() == target.mounts.len()
            && source
                .mounts
                .iter()
                .zip(&target.mounts)
                .all(|(source, target)| source.is_data_binding_equal(target)),
        "snapshot mount attachments differ from target VM"
    );
    if manifest.files.contains_key("egress-bootstrap")
        || !source.egress_policies.is_empty()
        || source
            .egress
            .as_ref()
            .is_some_and(|policy| policy.http.is_some())
    {
        let source_port = source
            .egress
            .as_ref()
            .and_then(|policy| policy.http.as_ref())
            .map(|http| http.port)
            .unwrap_or(source.egress_http_port);
        firemage_errors::ensure_state!(
            source_port == target.egress_http_port,
            "snapshot guest HTTP proxy port differs from target VM; use the saved guest-facing port"
        );
    }
    firemage_errors::ensure_state!(
        source.vcpus == target.vcpus && source.memory_mib == target.memory_mib,
        "snapshot CPU or memory differs from target VM"
    );
    firemage_errors::ensure_state!(
        source.memory_management == target.memory_management,
        "snapshot memory management differs from target VM"
    );
    firemage_errors::ensure_state!(
        source.initrd.is_some() == target.initrd.is_some(),
        "snapshot initrd configuration differs from target VM"
    );
    let drives = |spec: &VmSpec| {
        spec.drives
            .iter()
            .map(|drive| (drive.id.clone(), drive.read_only))
            .collect::<BTreeMap<_, _>>()
    };
    firemage_errors::ensure_state!(
        drives(source) == drives(target),
        "snapshot drives differ from target VM"
    );
    match (&source.network, &target.network) {
        (None, None) => (),
        (Some(source), Some(target)) => firemage_errors::ensure_state!(
            source.addresses() == target.addresses()
                && source.mac()?.eq_ignore_ascii_case(target.mac()?),
            "snapshot guest IP or MAC differs from target VM"
        ),
        _ => {
            return Err(firemage_errors::conflict!(
                "snapshot network interface differs from target VM"
            ));
        }
    }
    Ok(())
}

// Snapshot formats change only in minor releases, so a patch upgrade keeps restoring. Loading an
// older minor's format is upstream behavior this check does not rely on.
pub(super) fn ensure_firecracker(manifest: &SnapshotManifest, host: &Value) -> anyhow::Result<()> {
    let host = host["firecracker_version"]
        .as_str()
        .context("missing Firecracker version")?;
    let saved = &manifest.firecracker_version;
    let is_compatible = match (minor_release(host), minor_release(saved)) {
        (Some(host), Some(saved)) => host == saved,
        _ => host == saved,
    };
    firemage_errors::ensure_state!(
        is_compatible,
        "snapshot was saved by Firecracker {saved}; this host runs {host}, which cannot restore it"
    );
    Ok(())
}

pub(super) async fn ensure_devices(
    fc: &Firecracker,
    spec: &VmSpec,
    vsock: bool,
) -> anyhow::Result<Value> {
    let config = fc.call("GET", "/vm/config", Value::Null).await?;
    ensure_config_with_vsock(&config, spec, vsock)?;
    Ok(config)
}

#[cfg(test)]
pub(super) fn ensure_config(config: &Value, spec: &VmSpec) -> anyhow::Result<()> {
    ensure_config_with_vsock(config, spec, spec.is_provisioned())
}

fn ensure_config_with_vsock(config: &Value, spec: &VmSpec, vsock: bool) -> anyhow::Result<()> {
    anyhow::ensure!(config.is_object(), "invalid Firecracker configuration");
    if vsock {
        anyhow::ensure!(
            config["vsock"]["guest_cid"] == crate::web_shell::SHELL_CID
                && config["vsock"]["uds_path"] == crate::web_shell::JAILED_SHELL_SOCKET,
            "snapshot vsock differs from managed Web Terminal device"
        );
    } else {
        firemage_errors::ensure_state!(
            config["vsock"].is_null(),
            "snapshots do not support unmanaged vsock configuration"
        );
    }
    crate::memory_reclaim::ensure_configuration(&config["balloon"], spec)?;
    for field in ["cpu-config", "memory-hotplug"] {
        firemage_errors::ensure_state!(
            config[field].is_null(),
            "snapshots do not support unmanaged {field} configuration"
        );
    }
    firemage_errors::ensure_state!(
        config["pmem"].is_null() || config["pmem"].as_array().is_some_and(Vec::is_empty),
        "snapshots do not support persistent memory devices"
    );
    let machine = &config["machine-config"];
    anyhow::ensure!(
        machine["vcpu_count"] == spec.vcpus && machine["mem_size_mib"] == spec.memory_mib,
        "Firecracker CPU or memory differs from VM definition"
    );
    firemage_errors::ensure_state!(
        !machine["smt"].as_bool().unwrap_or(false),
        "snapshots do not support SMT"
    );
    firemage_errors::ensure_state!(
        machine["huge_pages"].is_null() || machine["huge_pages"] == "None",
        "snapshots do not support huge-page guests"
    );
    let boot = &config["boot-source"];
    anyhow::ensure!(
        boot["kernel_image_path"] == "/resources/kernel",
        "snapshot kernel is outside managed resources"
    );
    if spec.initrd.is_some() {
        anyhow::ensure!(
            boot["initrd_path"] == "/resources/initrd",
            "snapshot initrd is outside managed resources"
        );
    } else {
        anyhow::ensure!(boot["initrd_path"].is_null(), "unexpected snapshot initrd");
    }
    let disks = config["drives"]
        .as_array()
        .context("missing Firecracker drives")?;
    let mut expected = BTreeMap::from([(
        "rootfs".to_owned(),
        ("/resources/rootfs.ext4".to_owned(), false, true),
    )]);
    for drive in &spec.drives {
        expected.insert(
            drive.id.clone(),
            (
                format!("/resources/drive-{}.img", drive.id),
                drive.read_only,
                false,
            ),
        );
    }
    if disks.iter().any(|disk| disk["drive_id"] == "seed") {
        expected.insert("seed".into(), ("/resources/seed.ext4".into(), true, false));
    }
    anyhow::ensure!(
        disks.len() == expected.len(),
        "snapshot disk count differs from VM definition"
    );
    for disk in disks {
        let id = disk["drive_id"]
            .as_str()
            .context("missing snapshot drive ID")?;
        let (path, read_only, root) = expected.remove(id).context("unexpected snapshot drive")?;
        anyhow::ensure!(
            disk["path_on_host"] == path
                && disk["is_read_only"] == read_only
                && disk["is_root_device"] == root
                && disk["socket"].is_null(),
            "snapshot disk configuration differs from managed resources"
        );
    }
    let nics = config["network-interfaces"]
        .as_array()
        .context("missing Firecracker network interfaces")?;
    match &spec.network {
        None => anyhow::ensure!(nics.is_empty(), "unexpected snapshot network interface"),
        Some(net) => anyhow::ensure!(
            nics.len() == 1
                && nics[0]["iface_id"] == "eth0"
                && nics[0]["guest_mac"]
                    .as_str()
                    .is_some_and(|mac| net.mac().is_ok_and(|own| mac.eq_ignore_ascii_case(own))),
            "snapshot guest network interface differs from VM definition"
        ),
    }
    Ok(())
}
