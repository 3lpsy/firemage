use super::*;
use firemage_wire::{AssetAttachment, VmSpec};

fn asset(filename: &str, size_bytes: u64) -> FileAsset {
    FileAsset {
        source_kind: Default::default(),
        resolved_commit: None,
        id: "a".into(),
        alias: "a".into(),
        filename: filename.into(),
        size_bytes,
        sha256: "0".repeat(64),
        created_at: 0,
        updated_at: 0,
        vm_count: 0,
    }
}

fn vm(id: &str, userdata: bool, destinations: &[&str]) -> Vm {
    let mut spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name": id, "vcpus": 1, "memory_mib": 256, "boot_args": "", "files": [], "drives": [],
        "socket": "/run/x.sock",
    }))
    .unwrap();
    spec.userdata_asset = userdata.then(|| "asset".into());
    spec.attachments = destinations
        .iter()
        .map(|destination| AssetAttachment {
            attachment_id: None,
            refresh: Default::default(),
            install: Default::default(),
            directory_mode: Default::default(),
            asset_id: "asset".into(),
            destination: (*destination).into(),
            uid: 0,
            gid: 0,
            mode: 0o644,
        })
        .collect();
    Vm {
        started_run_id: None,
        shutdown_operation: None,
        maintenance_operation: None,
        id: id.into(),
        owner_id: "o".into(),
        spec,
        spec_revision: String::new(),
        state: VmState::Running,
        error: None,
        stop_operation: None,
    }
}

#[test]
fn edit_is_offered_for_small_likely_text_assets() {
    assert!(is_text_candidate(&asset("agent-init.sh", 1536)));
    assert!(!is_text_candidate(&asset("agent-init.sh", 2 * 1024 * 1024)));
    assert!(!is_text_candidate(&asset("overlay.tar.gz", 10)));
}

#[test]
fn usage_lists_each_role_and_counts_vms_once() {
    let vms = [
        vm("dx", true, &["/etc/init.sh"]),
        vm("ci", false, &["/opt/init.sh"]),
        vm("idle", false, &[]),
    ];
    let rows = usages(&vms, "asset");
    assert_eq!(
        rows.iter().map(|row| row.role.clone()).collect::<Vec<_>>(),
        [
            Role::Userdata,
            Role::Destination("/etc/init.sh".into()),
            Role::Destination("/opt/init.sh".into()),
        ]
    );
    assert_eq!(usage_summary(&rows), "2 VMs (1 userdata)");
    assert_eq!(usage_summary(&rows[2..]), "1 VM");
    assert_eq!(usage_summary(&[]), "No VMs");
}

#[test]
fn crlf_size_counts_the_carriage_returns() {
    assert_eq!(encoded_size("a\nb\n", LineEndings::Lf), 4);
    assert_eq!(encoded_size("a\nb\n", LineEndings::Crlf), 6);
    assert_eq!(short_sha("a5c439bfd8fc0123"), "a5c439bfd8fc");
}
