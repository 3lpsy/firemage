use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};

use firemage_wire::{
    AssetRefreshPolicy, AttachmentView, EgressStatus, FirecrackerCall, GuestDirectory,
    GuestFileEntry, GuestFileKind, LaunchPlan, LogPage, LogStream, SeedEntry, VmConfigExport,
    VmUpdateCapability, VmUpdateMode, VmUpdateStatus, VolumeDisk, VolumeView,
};
use firemage_wire_vm_log::{VmLogLevel, VmLogPage, VmLogRecord, VmLogSource, VmLogSummary};
use serde_json::json;

use super::session::CLOCK_EPOCH_MS;

pub fn demo_vm_update_status() -> VmUpdateStatus {
    VmUpdateStatus {
        spec_revision: "rev-demo-1".to_owned(),
        legacy_shell: false,
        fields: vec![
            VmUpdateCapability {
                field: "vcpus".to_owned(),
                mode: VmUpdateMode::Restart,
                reason: Some("Stop the VM to change CPU count".to_owned()),
            },
            VmUpdateCapability {
                field: "description".to_owned(),
                mode: VmUpdateMode::Live,
                reason: None,
            },
        ],
        operation: None,
    }
}

pub fn demo_vm_attachments() -> Vec<AttachmentView> {
    vec![AttachmentView {
        attachment_id: Some("00000000-0000-4000-8000-000000000901".to_owned()),
        refresh: Some(AssetRefreshPolicy::Cached),
        install: None,
        directory_mode: None,
        kind: "file".to_owned(),
        name: "bootstrap-script".to_owned(),
        destination: "/etc/firemage/bootstrap.sh".to_owned(),
        uid: 0,
        gid: 0,
        mode: 0o755,
    }]
}

pub fn demo_vm_volumes() -> Vec<VolumeView> {
    vec![VolumeView {
        name: "cache".to_owned(),
        guest_path: "/var/cache/build".to_owned(),
        size_mib: 2048,
        disk: Some(VolumeDisk {
            capacity_bytes: 2048 * 1024 * 1024,
            allocated_bytes: 384 * 1024 * 1024,
        }),
    }]
}

pub fn demo_vm_egress() -> EgressStatus {
    EgressStatus {
        socks: None,
        desired_generation: None,
        applied_generation: None,
        enabled: true,
        active: true,
        restricted_network: true,
        gateway: Some(IpAddr::V4(Ipv4Addr::new(10, 66, 0, 1))),
        gateways: vec![IpAddr::V4(Ipv4Addr::new(10, 66, 0, 1))],
        proxy_endpoints: vec!["http://10.66.0.1:3128".to_owned()],
        proxy_url: Some("http://10.66.0.1:3128".to_owned()),
        http_rules: Some(Vec::new()),
        tunnels: Vec::new(),
        http_routes: Vec::new(),
        ca_url: "/v1/egress/ca".to_owned(),
        ca_fingerprint: Some("sha256:fixture-ca-fingerprint".to_owned()),
    }
}

pub fn demo_vm_config_export() -> VmConfigExport {
    VmConfigExport {
        toml: concat!(
            "version = 1\n",
            "kernel_alias = \"stable-6.12\"\n",
            "egress_policy_aliases = [\"ci-packages\"]\n\n",
            "[vm]\n",
            "name = \"sandbox-worker\"\n",
            "kind = \"persistent\"\n",
            "vcpus = 2\n",
            "memory_mib = 1024\n",
        )
        .to_owned(),
    }
}

pub fn demo_vm_launch_plan() -> LaunchPlan {
    LaunchPlan {
        command: vec![
            "/usr/bin/jailer".to_owned(),
            "--id".to_owned(),
            "sandbox-worker".to_owned(),
            "--exec-file".to_owned(),
            "/usr/bin/firecracker".to_owned(),
        ],
        calls: vec![
            FirecrackerCall::put(
                "/machine-config",
                json!({ "vcpu_count": 2, "mem_size_mib": 1024 }),
            ),
            FirecrackerCall::put(
                "/boot-source",
                json!({ "kernel_image_path": "vmlinux-6.12", "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw" }),
            ),
            FirecrackerCall::put("/actions", json!({ "action_type": "InstanceStart" })),
        ],
        seed: vec![
            SeedEntry {
                path: "userdata".to_owned(),
                destination: Some("/var/lib/firemage/userdata".to_owned()),
                mode: 0o700,
                source: "inline userdata".to_owned(),
            },
            SeedEntry {
                path: "bootstrap.sh".to_owned(),
                destination: Some("/etc/firemage/bootstrap.sh".to_owned()),
                mode: 0o755,
                source: "asset bootstrap-script".to_owned(),
            },
        ],
    }
}

pub fn demo_guest_directory() -> GuestDirectory {
    GuestDirectory {
        inode: 2,
        entries: vec![
            GuestFileEntry {
                inode: 11,
                name: "etc".to_owned(),
                kind: GuestFileKind::Directory,
                size_bytes: None,
                uid: 0,
                gid: 0,
                mode: 0o755,
            },
            GuestFileEntry {
                inode: 12,
                name: "workspace".to_owned(),
                kind: GuestFileKind::Directory,
                size_bytes: None,
                uid: 1000,
                gid: 1000,
                mode: 0o755,
            },
            GuestFileEntry {
                inode: 14,
                name: "README.txt".to_owned(),
                kind: GuestFileKind::File,
                size_bytes: Some(1_280),
                uid: 0,
                gid: 0,
                mode: 0o644,
            },
        ],
        max_file_bytes: 16 * 1024 * 1024,
    }
}

pub fn demo_serial_log() -> LogPage {
    LogPage {
        text: concat!(
            "[    0.000000] Linux version 6.12.111-firemage\n",
            "[    0.412104] EXT4-fs (vda): mounted filesystem read-write\n",
            "[    0.840022] firemage-guest: control channel ready\n",
            "[    1.104519] Sandbox worker booted\n",
        )
        .to_owned(),
        stderr: String::new(),
        base64: "WyAgICAwLjAwMDAwMF0gTGludXggdmVyc2lvbiA2LjEyLjExMS1maXJlbWFnZQpbICAgIDAuNDEyMTA0XSBFWFQ0LWZzICh2ZGEpOiBtb3VudGVkIGZpbGVzeXN0ZW0gcmVhZC13cml0ZQpbICAgIDAuODQwMDIyXSBmaXJlbWFnZS1ndWVzdDogY29udHJvbCBjaGFubmVsIHJlYWR5ClsgICAgMS4xMDQ1MTldIFNhbmRib3ggd29ya2VyIGJvb3RlZAo=".to_owned(),
        offset: 196,
        reset: false,
        stream: LogStream::Serial,
        legacy_available: false,
        segments: 1,
        first_segment: 1,
    }
}

pub fn demo_firecracker_log() -> LogPage {
    LogPage {
        text: concat!(
            "2026-06-15T11:55:00.120Z [INFO] Firecracker v1.11.0 started\n",
            "2026-06-15T11:55:00.142Z [INFO] Configured 2 vCPUs and 1024 MiB RAM\n",
            "2026-06-15T11:55:00.190Z [INFO] InstanceStart completed\n",
        )
        .to_owned(),
        stderr: String::new(),
        base64: String::new(),
        offset: 184,
        reset: false,
        stream: LogStream::Firecracker,
        legacy_available: false,
        segments: 1,
        first_segment: 1,
    }
}

pub fn demo_vm_logs() -> VmLogPage {
    VmLogPage {
        records: vec![
            VmLogRecord {
                seq: 1,
                at: CLOCK_EPOCH_MS - 300_000,
                level: VmLogLevel::Info,
                source: VmLogSource::Lifecycle,
                message: "VM transitioned from starting to running".to_owned(),
                fields: BTreeMap::from([("state".to_owned(), "running".to_owned())]),
            },
            VmLogRecord {
                seq: 2,
                at: CLOCK_EPOCH_MS - 120_000,
                level: VmLogLevel::Info,
                source: VmLogSource::Agent,
                message: "Guest control channel connected".to_owned(),
                fields: BTreeMap::new(),
            },
        ],
        next: None,
        bytes: 512,
        cap: 4 * 1024 * 1024,
    }
}

pub fn demo_vm_log_summary() -> VmLogSummary {
    VmLogSummary {
        total: 2,
        by_source: BTreeMap::from([(VmLogSource::Lifecycle, 1), (VmLogSource::Agent, 1)]),
        by_level: BTreeMap::from([(VmLogLevel::Info, 2)]),
        first_at: Some(CLOCK_EPOCH_MS - 300_000),
        last_at: Some(CLOCK_EPOCH_MS - 120_000),
        bytes: 512,
        cap: 4 * 1024 * 1024,
    }
}
