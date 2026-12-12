use std::path::PathBuf;

use firemage_config::{ConfigView, ManagedConfig, Server};
use firemage_wire::{
    DirectoryUsage, HostStorage, HostSummary, HostUpdateJournal, HostUpdateStatus,
    ImageCacheSource, ImageCacheUsage, VmCounts,
};

use super::session::CLOCK_SECS;

pub fn demo_host() -> HostSummary {
    HostSummary {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        uptime_seconds: Some(432_000),
        kvm_available: true,
        cpus: 16,
        memory_total_bytes: 64 * 1024 * 1024 * 1024,
        memory_available_bytes: 48 * 1024 * 1024 * 1024,
        vms: VmCounts {
            total: 2,
            running: 1,
            stopped: 1,
            ..VmCounts::default()
        },
        networks: 1,
        users: Some(2),
        findings: Vec::new(),
        storage: Some(HostStorage {
            measured_at: CLOCK_SECS as u64,
            directories: vec![
                DirectoryUsage {
                    name: "vms".to_owned(),
                    path: "/var/lib/firemage/vms".to_owned(),
                    allocated_bytes: 2 * 1024 * 1024 * 1024,
                    complete: true,
                },
                DirectoryUsage {
                    name: "image-cache".to_owned(),
                    path: "/var/lib/firemage/image-cache".to_owned(),
                    allocated_bytes: 768 * 1024 * 1024,
                    complete: true,
                },
                DirectoryUsage {
                    name: "snapshots".to_owned(),
                    path: "/var/lib/firemage/snapshots".to_owned(),
                    allocated_bytes: 128 * 1024 * 1024,
                    complete: true,
                },
            ],
        }),
    }
}

pub fn empty_host() -> HostSummary {
    HostSummary {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        uptime_seconds: Some(3_600),
        kvm_available: true,
        cpus: 16,
        memory_total_bytes: 64 * 1024 * 1024 * 1024,
        memory_available_bytes: 60 * 1024 * 1024 * 1024,
        vms: VmCounts::default(),
        networks: 0,
        users: Some(1),
        findings: Vec::new(),
        storage: Some(HostStorage {
            measured_at: CLOCK_SECS as u64,
            directories: Vec::new(),
        }),
    }
}

pub fn demo_host_updates() -> HostUpdateStatus {
    HostUpdateStatus {
        available: false,
        current_version: env!("CARGO_PKG_VERSION").to_owned(),
        version: None,
        release_id: None,
        notes: None,
        releases_url: None,
        blocked: Vec::new(),
        last_update: None,
    }
}

pub fn available_host_updates() -> HostUpdateStatus {
    HostUpdateStatus {
        available: true,
        current_version: env!("CARGO_PKG_VERSION").to_owned(),
        version: Some("0.46.0".to_owned()),
        release_id: Some("rel-0-46-0".to_owned()),
        notes: Some(
            "Improved snapshot restore speed and refreshed rootless guest helper.".to_owned(),
        ),
        releases_url: Some("https://releases.example.test/firemage/v0.46.0".to_owned()),
        blocked: Vec::new(),
        last_update: Some(HostUpdateJournal {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            phase: "completed".to_owned(),
            message: "Updated cleanly with zero interrupted VMs.".to_owned(),
        }),
    }
}

pub fn demo_image_cache() -> ImageCacheUsage {
    ImageCacheUsage {
        max_bytes: 16 * 1024 * 1024 * 1024,
        used_bytes: 768 * 1024 * 1024,
        blobs: 18,
        sources: vec![ImageCacheSource {
            name: "registry.example.test/images/ubuntu".to_owned(),
            blobs: 12,
            bytes: 512 * 1024 * 1024,
            last_used: Some(CLOCK_SECS - 1_800),
        }],
    }
}

/// Builds a writable server configuration view using the real `ManagedConfig` serializer.
pub fn demo_config() -> ConfigView {
    let effective = Server {
        listen: Some("127.0.0.1:8080".to_owned()),
        data_dir: Some(PathBuf::from("/var/lib/firemage")),
        kernel_dir: Some(PathBuf::from("/var/lib/firemage/kernels")),
        public_url: Some("https://firemage.example.test".to_owned()),
        session_ttl: Some(86_400),
        ..Server::default()
    };
    let managed = ManagedConfig::new(
        Some(PathBuf::from("/etc/firemage/server.toml")),
        Server::default(),
        effective,
    );
    match managed.view() {
        Ok(view) => view,
        Err(_) => ConfigView {
            updater_key_fingerprint: None,
            toml: "[server]\nlisten = \"127.0.0.1:8080\"\n".to_owned(),
            revision: "rev-config-1".to_owned(),
            effective: serde_json::json!({}),
            effective_after_restart: serde_json::json!({}),
            overrides: Vec::new(),
            restart_required: Vec::new(),
            writable: true,
            host_only: vec!["listen".to_owned(), "data_dir".to_owned()],
            fields: Vec::new(),
            changed_fields: Vec::new(),
        },
    }
}

/// Builds a read-only server configuration view (`writable = false`).
pub fn readonly_config() -> ConfigView {
    let mut view = demo_config();
    view.writable = false;
    view
}

/// Builds a `POST /v1/config/validate` review payload.
pub fn demo_config_validation() -> serde_json::Value {
    serde_json::json!({
        "toml": demo_config().toml,
        "restart_required": ["listen"],
    })
}
