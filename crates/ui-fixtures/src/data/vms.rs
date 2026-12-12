use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use firemage_mount_types::{AttachmentDefinition, Direction, MountStartup, Permissions};
use firemage_wire::{
    Asset, AssetAttachment, AssetDirectoryMode, AssetInstallPolicy, AssetRefreshPolicy, BootFile,
    EnvironmentValue, FileEncoding, MemoryManagement, MonitoringLevel, MonitoringSpec,
    NetworkAttachment, OutboundConnection, Page, PolicyAttachments, ServiceAttachment, Vm,
    VmInventorySummary, VmKind, VmPage, VmSecurity, VmSpec, VmState, Volume,
};
use serde_json::json;

use super::session::{
    DEMO_ASSET_ID, DEMO_JOB_ID, DEMO_MOUNT_ID, DEMO_NETWORK_ID, DEMO_POLICY_ID, DEMO_ROUTE_ID,
    DEMO_SERVICE_ID, DEMO_USER_ID, DEMO_VM_ID,
};
use super::shell::demo_web_terminal;

pub fn demo_vms() -> Vec<Vm> {
    vec![running_vm(), stopped_job_vm()]
}

pub fn stopped_persistent_vm() -> Vm {
    let mut vm = running_vm();
    vm.state = VmState::Stopped;
    vm
}

pub fn web_shell_vm() -> Vm {
    let mut vm = running_vm();
    vm.spec.web_terminal = Some(demo_web_terminal());
    vm
}

pub fn demo_vm_page() -> VmPage {
    vm_page_from(demo_vms())
}

pub fn vm_page_from(items: Vec<Vm>) -> VmPage {
    let count = items.len() as u64;
    let running = items
        .iter()
        .filter(|vm| vm.state == VmState::Running)
        .count() as u64;
    let vcpus = items
        .iter()
        .filter(|vm| vm.state == VmState::Running)
        .map(|vm| u64::from(vm.spec.vcpus))
        .sum();
    let memory_mib = items
        .iter()
        .filter(|vm| vm.state == VmState::Running)
        .map(|vm| u64::from(vm.spec.memory_mib))
        .sum();
    VmPage {
        records: Page {
            items,
            total: count,
            resource_total: count,
            page: 1,
            per_page: 25,
        },
        summary: VmInventorySummary {
            running,
            vcpus,
            memory_mib,
        },
    }
}

pub fn running_vm() -> Vm {
    let mut vm = base_vm(
        DEMO_VM_ID,
        "sandbox-worker",
        "Persistent build and test microVM",
        VmKind::Persistent,
        VmState::Running,
        "registry.example.test/images/ubuntu:24.04",
        4096,
        2,
        1024,
        Ipv4Addr::new(10, 66, 0, 10),
        "02:42:0a:42:00:0a",
        "rev-demo-1",
    );
    vm.spec.egress_policies = PolicyAttachments::from(vec![DEMO_POLICY_ID.to_owned()]);
    vm.spec.monitoring.level = MonitoringLevel::Metadata;
    vm.spec.environment = BTreeMap::from([
        (
            "RUST_LOG".to_owned(),
            EnvironmentValue::Plain("info".to_owned()),
        ),
        (
            "REGISTRY_TOKEN".to_owned(),
            EnvironmentValue::Secret {
                secret: "registry-pull-token".to_owned(),
            },
        ),
    ]);
    vm.spec.userdata = Some("#!/bin/sh\necho \"Sandbox worker booted\"\n".to_owned());
    vm.spec.metadata = Some(json!({ "role": "ci-worker", "tier": "standard" }));
    vm.spec.files = vec![BootFile {
        path: "motd.txt".to_owned(),
        content: "Managed Firemage sandbox\n".to_owned(),
        encoding: FileEncoding::Utf8,
        destination: Some("/etc/motd".to_owned()),
        uid: 0,
        gid: 0,
        mode: 0o644,
    }];
    vm.spec.attachments = vec![AssetAttachment {
        attachment_id: Some("00000000-0000-4000-8000-000000000901".to_owned()),
        refresh: AssetRefreshPolicy::Cached,
        install: AssetInstallPolicy::EveryStart,
        directory_mode: AssetDirectoryMode::Replace,
        asset_id: DEMO_ASSET_ID.to_owned(),
        destination: "/etc/firemage/bootstrap.sh".to_owned(),
        uid: 0,
        gid: 0,
        mode: 0o755,
    }];
    vm.spec.mounts = vec![AttachmentDefinition {
        mount_id: DEMO_MOUNT_ID.to_owned(),
        guest_path: "/workspace".to_owned(),
        direction: Direction::Bidirectional,
        read_only: false,
        startup: MountStartup::Blocking,
        permissions: Permissions::default(),
    }];
    vm.spec.services = vec![ServiceAttachment {
        service_map_id: DEMO_SERVICE_ID.to_owned(),
        route_id: DEMO_ROUTE_ID.to_owned(),
    }];
    vm.spec.volumes = vec![Volume {
        name: "cache".to_owned(),
        size_mib: 2048,
        guest_path: "/var/cache/build".to_owned(),
    }];
    vm
}

pub fn stopped_job_vm() -> Vm {
    let mut vm = base_vm(
        DEMO_JOB_ID,
        "nightly-check",
        "Disposable job microVM",
        VmKind::Job,
        VmState::Stopped,
        "registry.example.test/images/alpine:3.22",
        1024,
        1,
        512,
        Ipv4Addr::new(10, 66, 0, 11),
        "02:42:0a:42:00:0b",
        "rev-job-1",
    );
    vm.spec.keep_latest = Some(5);
    vm.spec.terminal = false;
    vm.spec.guest_agent = false;
    vm
}

#[allow(clippy::too_many_arguments)]
fn base_vm(
    id: &str,
    name: &str,
    description: &str,
    kind: VmKind,
    state: VmState,
    image: &str,
    size_mib: u64,
    vcpus: u8,
    memory_mib: u32,
    address: Ipv4Addr,
    mac: &str,
    spec_revision: &str,
) -> Vm {
    Vm {
        id: id.to_owned(),
        owner_id: DEMO_USER_ID.to_owned(),
        spec: VmSpec {
            socks_listener: None,
            services: Vec::new(),
            security: VmSecurity::default(),
            name: name.to_owned(),
            description: Some(description.to_owned()),
            kind: Some(kind),
            keep_latest: None,
            terminal: true,
            web_terminal: None,
            guest_agent: true,
            mounts: Vec::new(),
            mount_init: None,
            workload: None,
            kernel: Some(Asset::Kernel {
                name: "vmlinux-6.12".to_owned(),
            }),
            rootfs: Some(Asset::Oci {
                image: image.to_owned(),
                size_mib,
                registry: None,
                connection: Some(OutboundConnection::direct()),
            }),
            initrd: None,
            vcpus,
            memory_mib,
            memory_management: MemoryManagement::default(),
            boot_args: "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw".to_owned(),
            socket: None,
            network: Some(NetworkAttachment {
                network: DEMO_NETWORK_ID.to_owned(),
                address: Some(address),
                address6: None,
                mac: Some(mac.to_owned()),
            }),
            egress: None,
            egress_policies: PolicyAttachments::default(),
            egress_http_port: 3128,
            monitoring: MonitoringSpec::default(),
            environment: BTreeMap::new(),
            metadata: None,
            userdata: None,
            userdata_asset: None,
            userdata_asset_refresh: AssetRefreshPolicy::Cached,
            files: Vec::new(),
            attachments: Vec::new(),
            secret_attachments: Vec::new(),
            drives: Vec::new(),
            volumes: Vec::new(),
        },
        spec_revision: spec_revision.to_owned(),
        state,
        error: None,
        started_run_id: None,
        stop_operation: None,
        shutdown_operation: None,
        maintenance_operation: None,
    }
}
