use firemage_wire::{Asset, FirecrackerCall, NetworkAttachment, VmSpec};
use serde_json::json;
use std::{net::Ipv4Addr, path::PathBuf};

/// Guest network wiring resolved from the VM's network definition.
pub(crate) struct ResolvedNetwork {
    pub attachment: NetworkAttachment,
    pub mac: String,
    pub gateway: Option<Ipv4Addr>,
    pub netmask: Option<Ipv4Addr>,
    pub tap: String,
}
/// Host paths and devices as Firecracker will see them; missing entries are omitted.
pub(crate) struct PrepareInputs {
    pub kernel: PathBuf,
    pub rootfs: PathBuf,
    pub initrd: Option<PathBuf>,
    pub seed: Option<PathBuf>,
    /// Drive id, path and read-only flag in definition order; volumes follow user drives.
    pub drives: Vec<(String, PathBuf, bool)>,
    pub vsock: Option<PathBuf>,
    pub network: Option<ResolvedNetwork>,
}
/// Kernel command line with the seed, managed init and static IP additions.
pub(crate) fn boot_args(spec: &VmSpec, inputs: &PrepareInputs) -> String {
    let mut args = spec.boot_args.clone();
    if inputs.seed.is_some() {
        args += " firemage.seed=1";
    }
    if matches!(spec.rootfs, Some(Asset::Oci { .. })) {
        args += " init=/firemage-init";
    }
    if let Some(net) = &inputs.network
        && let (Some(address), Some(gateway), Some(netmask)) =
            (net.attachment.address, net.gateway, net.netmask)
    {
        args += &format!(" ip={}::{}:{}::eth0:off", address, gateway, netmask);
    }
    args
}
/// Ordered Firecracker API calls that configure a fresh VMM from the spec.
pub(crate) fn firecracker_calls(spec: &VmSpec, inputs: &PrepareInputs) -> Vec<FirecrackerCall> {
    let mut calls = vec![FirecrackerCall::put(
        "/machine-config",
        json!({"vcpu_count":spec.vcpus,"mem_size_mib":spec.memory_mib,"track_dirty_pages":true}),
    )];
    if spec.memory_management.reclaim {
        calls.push(FirecrackerCall::put(
            "/balloon",
            crate::memory_reclaim::configuration(),
        ));
    }
    let mut boot = json!({"kernel_image_path":inputs.kernel,"boot_args":boot_args(spec, inputs)});
    if let Some(initrd) = &inputs.initrd {
        boot["initrd_path"] = json!(initrd);
    }
    calls.push(FirecrackerCall::put("/boot-source", boot));
    calls.push(FirecrackerCall::put(
        "/drives/rootfs",
        json!({"drive_id":"rootfs","path_on_host":inputs.rootfs,"is_root_device":true,"is_read_only":false}),
    ));
    if let Some(seed) = &inputs.seed {
        calls.push(FirecrackerCall::put(
            "/drives/seed",
            json!({"drive_id":"seed","path_on_host":seed,"is_root_device":false,"is_read_only":true}),
        ));
    }
    for (id, path, read_only) in &inputs.drives {
        calls.push(FirecrackerCall::put(
            format!("/drives/{id}"),
            json!({"drive_id":id,"path_on_host":path,"is_root_device":false,"is_read_only":read_only}),
        ));
    }
    if let Some(uds_path) = &inputs.vsock {
        calls.push(FirecrackerCall::put(
            "/vsock",
            json!({"guest_cid":crate::web_shell::SHELL_CID,"uds_path":uds_path}),
        ));
    }
    if let Some(net) = &inputs.network {
        calls.push(FirecrackerCall::put(
            "/network-interfaces/eth0",
            json!({"iface_id":"eth0","host_dev_name":net.tap,"guest_mac":net.mac}),
        ));
        if let Some(metadata) = &spec.metadata {
            calls.push(FirecrackerCall::put(
                "/mmds/config",
                json!({"version":"V2","network_interfaces":["eth0"]}),
            ));
            calls.push(FirecrackerCall::put("/mmds", metadata.clone()));
        }
    }
    calls
}
