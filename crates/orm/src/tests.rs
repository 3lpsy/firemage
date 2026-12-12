//! Rows holding secrets or serialized VM definitions never print those columns.
use crate::{egress_policies, snapshots, upstream_proxies, users, vm_runs, vm_shell_sessions, vms};

const SENTINEL: &str = "sentinel-0123456789abcdef";

#[test]
fn secret_bearing_columns_never_print() {
    let user = users::Model {
        id: "u".into(),
        username: "admin".into(),
        password_hash: Some(SENTINEL.into()),
        admin: true,
        disabled: false,
        oidc_subject: None,
        oidc_issuer: None,
    };
    let vm = vms::Model {
        id: "v".into(),
        owner_id: "u".into(),
        name: "vm".into(),
        spec: SENTINEL.into(),
        state: "stopped".into(),
        error: None,
        socket: "/run/vm.sock".into(),
        pid: None,
        process_start: None,
    };
    let run = vm_runs::Model {
        id: "r".into(),
        vm_id: "v".into(),
        owner_id: "u".into(),
        number: 1,
        state: "running".into(),
        exit_code: None,
        error: None,
        started_at: 0,
        finished_at: None,
        overrides: Some(SENTINEL.into()),
        effective_monitoring: None,
        disk_bytes: 0,
        network_rows: 0,
        network_bytes: 0,
    };
    let policy = egress_policies::Model {
        id: "p".into(),
        owner_id: "u".into(),
        alias: "api".into(),
        revision: 1,
        spec: SENTINEL.into(),
    };
    let proxy = upstream_proxies::Model {
        id: "x".into(),
        owner_id: "u".into(),
        alias: "corp".into(),
        revision: 1,
        spec: SENTINEL.into(),
        ca_secret: None,
    };
    let snapshot = snapshots::Model {
        id: "s".into(),
        owner_id: "u".into(),
        alias: "base".into(),
        source_vm_id: None,
        source_vm_name: "vm".into(),
        created_at: 0,
        size_bytes: 0,
        expanded_bytes: 0,
        sha256: "00".into(),
        trusted: false,
        manifest: SENTINEL.into(),
    };
    let session = vm_shell_sessions::Model {
        vm_id: "v".into(),
        name: "codex".into(),
        owner_id: "u".into(),
        command: SENTINEL.into(),
        user: None,
        cwd: None,
        created_at_ms: 0,
    };
    for printed in [
        format!("{user:?}"),
        format!("{vm:?}"),
        format!("{run:?}"),
        format!("{policy:?}"),
        format!("{proxy:?}"),
        format!("{snapshot:?}"),
        format!("{session:?}"),
    ] {
        assert!(!printed.contains(SENTINEL), "{printed}");
    }
}
