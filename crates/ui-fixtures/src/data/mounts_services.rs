use std::net::{IpAddr, Ipv4Addr};

use firemage_mount_types::{
    ConflictPolicy, Direction, Limits, MountAttachmentStatus, MountDiagnosticSnapshot,
    MountDiagnostics, MountHealth, MountInitialState, MountRunPhase, MountSource, MountStartup,
    MountStatusAvailability, Permissions, VmMountStatus, default_ignore_patterns,
    default_include_patterns,
};
use firemage_wire::{
    CatalogMount, CatalogServiceMap, GuestFamily, MountDefinition, MountGrant, MountVmReference,
    ServiceBackend, ServiceBind, ServiceEvent, ServiceEventPage, ServiceLimits, ServiceListener,
    ServiceMapDefinition, ServiceMapStatus, ServiceMonitoring, ServiceRoute, ServiceRouteStatus,
    ServiceState, ServiceVmReference,
};

use super::session::{
    CLOCK_EPOCH_MS, DEMO_MEMBER_ID, DEMO_MOUNT_ID, DEMO_ROUTE_ID, DEMO_SERVICE_ID, DEMO_USER_ID,
    DEMO_VM_ID,
};

pub fn demo_mounts() -> Vec<CatalogMount> {
    vec![CatalogMount {
        id: DEMO_MOUNT_ID.to_owned(),
        owner_id: DEMO_USER_ID.to_owned(),
        revision: 2,
        definition: MountDefinition {
            name: "workspace-src".to_owned(),
            source: MountSource::Local {
                path: "/srv/sandboxes/workspace".to_owned(),
            },
            ignore: default_ignore_patterns(),
            include: default_include_patterns(),
            conflict_policy: ConflictPolicy::HostWins,
            limits: Limits::default(),
            permissions: Permissions::default(),
        },
        attachments: vec![MountVmReference {
            vm_id: DEMO_VM_ID.to_owned(),
            guest_path: "/workspace".to_owned(),
            direction: Direction::Bidirectional,
        }],
        grants: vec![MountGrant {
            user_id: DEMO_MEMBER_ID.to_owned(),
            write: false,
        }],
        can_write: true,
    }]
}

pub fn demo_vm_mount_status() -> VmMountStatus {
    let run_token = Some("00000000-0000-4000-8000-000000000410".to_owned());
    VmMountStatus {
        availability: MountStatusAvailability::Current,
        phase: MountRunPhase::Active,
        run_token: run_token.clone(),
        mounts: vec![MountAttachmentStatus {
            mount_id: DEMO_MOUNT_ID.to_owned(),
            guest_path: "/workspace".to_owned(),
            startup: MountStartup::Blocking,
            boot_startup: Some(MountStartup::Blocking),
            run_token,
            binding_generation: Some(1),
            initial: MountInitialState::Complete,
            health: MountHealth::Healthy,
            completed_revision: Some(14),
            completed_at_ms: Some((CLOCK_EPOCH_MS - 30_000) as u64),
            error: None,
        }],
    }
}

pub fn demo_vm_mount_diagnostics() -> Vec<MountDiagnostics> {
    vec![MountDiagnostics {
        mount_id: DEMO_MOUNT_ID.to_owned(),
        current: MountDiagnosticSnapshot {
            observed_at_ms: (CLOCK_EPOCH_MS - 30_000) as u64,
            activity: None,
            error: None,
            issues: Vec::new(),
            issues_truncated: false,
            scan_complete: true,
            watched_issue_set: None,
            issue_resolution: None,
        },
        retained: Vec::new(),
        retained_truncated: false,
    }]
}

pub fn demo_service_maps() -> Vec<CatalogServiceMap> {
    vec![CatalogServiceMap {
        id: DEMO_SERVICE_ID.to_owned(),
        owner_id: DEMO_USER_ID.to_owned(),
        revision: 1,
        definition: ServiceMapDefinition {
            alias: "preview-http".to_owned(),
            enabled: true,
            listener: ServiceListener::Http {
                bind: ServiceBind {
                    address: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
                    port: 8440,
                },
                tls: None,
            },
            routes: vec![ServiceRoute {
                id: DEMO_ROUTE_ID.to_owned(),
                name: "web".to_owned(),
                hostnames: vec!["preview.example.test".to_owned()],
                guest_port: 8080,
                guest_family: GuestFamily::Auto,
                backend: ServiceBackend::Plain,
                websocket: true,
            }],
            limits: ServiceLimits::default(),
            monitoring: ServiceMonitoring::Metadata,
        },
        attachments: vec![ServiceVmReference {
            vm_id: DEMO_VM_ID.to_owned(),
            route_id: DEMO_ROUTE_ID.to_owned(),
        }],
        status: ServiceMapStatus {
            state: ServiceState::Ready,
            routes: vec![ServiceRouteStatus {
                route_id: DEMO_ROUTE_ID.to_owned(),
                vm_id: Some(DEMO_VM_ID.to_owned()),
                run_id: None,
                generation: Some(1),
                state: ServiceState::Ready,
            }],
            certificates: Vec::new(),
            error: None,
        },
    }]
}

pub fn demo_service_events() -> ServiceEventPage {
    ServiceEventPage {
        events: vec![ServiceEvent {
            id: 101,
            service_map_id: DEMO_SERVICE_ID.to_owned(),
            route_id: Some(DEMO_ROUTE_ID.to_owned()),
            vm_id: Some(DEMO_VM_ID.to_owned()),
            run_id: None,
            connection_id: "conn-101".to_owned(),
            generation: 1,
            protocol: "http".to_owned(),
            state: "closed".to_owned(),
            started_at_ms: CLOCK_EPOCH_MS - 45_000,
            updated_at_ms: CLOCK_EPOCH_MS - 44_920,
            bytes_in: 1_024,
            bytes_out: 24_576,
            client_address: Some("10.66.0.1".to_owned()),
            hostname: Some("preview.example.test".to_owned()),
            method: Some("GET".to_owned()),
            path: Some("/healthz".to_owned()),
            status: Some(200),
            termination: Some("normal".to_owned()),
        }],
        next_cursor: None,
        resource_total: 1,
    }
}
