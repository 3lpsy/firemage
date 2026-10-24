use crate::Runtime;
use firemage_wire::VmSpec;

#[path = "tests/capability_reply_tests.rs"]
mod capability_reply_tests;
#[path = "tests/mount_run_tests.rs"]
mod mount_run_tests;

#[tokio::test]
async fn boot_transport_identity_is_independent_of_optional_attachments() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let spec:VmSpec=serde_json::from_value(serde_json::json!({"name":"control","guest_agent":true,"rootfs":{"kind":"oci","image":"example/guest:1","size_mib":128}})).unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "control",
        serde_json::to_string(&spec).unwrap(),
        "/unused.sock".into(),
    )
    .await
    .unwrap();
    let pid = std::process::id() as i32;
    firemage_queries::set_process(&db, &row.id, pid, crate::process::identity(pid).unwrap())
        .await
        .unwrap();
    let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    runtime.record_guest_boot(&row, &spec).await.unwrap();
    assert!(runtime.is_managed_control_boot(&row));
    assert!(runtime.is_recorded_vsock(&row.id, &spec).unwrap());
    assert_eq!(
        runtime.guest_mount_port(&row),
        firemage_guest_control_protocol::MOUNT_PORT
    );
    let mut changed = row.clone();
    changed.process_start = Some("another-generation".into());
    assert!(!runtime.is_managed_control_boot(&changed));
    let snapshot = runtime.guest_boot_snapshot(&row.id).unwrap().unwrap();
    runtime
        .restore_guest_boot_snapshot(&row.id, &snapshot)
        .unwrap();
    assert!(runtime.is_recorded_vsock(&row.id, &spec).unwrap());
    let mut byo = spec.clone();
    byo.rootfs = None;
    byo.web_terminal = Some(Default::default());
    runtime.record_guest_boot(&row, &byo).await.unwrap();
    assert!(
        runtime.is_managed_control_boot(&row),
        "new BYO terminals use privileged ports"
    );
    let mut legacy = runtime.guest_boot_snapshot(&row.id).unwrap().unwrap();
    legacy["control"] = serde_json::json!(false);
    runtime
        .restore_guest_boot_snapshot(&row.id, &legacy)
        .unwrap();
    assert!(
        !runtime.is_managed_control_boot(&row),
        "legacy snapshots retain their original port contract"
    );
    assert_eq!(
        runtime.guest_mount_port(&row),
        firemage_mount_protocol::PORT
    );
}

#[tokio::test]
async fn closing_a_shell_releases_its_lease_and_revocation_closes_the_real_socket() {
    use tokio::io::AsyncReadExt;
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        Default::default(),
    );
    let (host, mut guest) = tokio::net::UnixStream::pair().unwrap();
    let shell = runtime.track_shell_connection("vm", host).unwrap();
    assert_eq!(runtime.shell_connections.lock().unwrap().len(), 1);
    drop(shell);
    assert!(runtime.shell_connections.lock().unwrap().is_empty());
    assert_eq!(guest.read(&mut [0; 1]).await.unwrap(), 0);
    let (host, mut guest) = tokio::net::UnixStream::pair().unwrap();
    let _shell = runtime.track_shell_connection("vm", host).unwrap();
    runtime.revoke_shell_connections("vm");
    assert_eq!(guest.read(&mut [0; 1]).await.unwrap(), 0);
}

#[test]
fn usb_replies_cannot_replace_control_generation_or_claim_unbounded_capability() {
    use firemage_guest_control_protocol::{Command, Request, Response, Status, UsbStatus, VERSION};
    let request = Request {
        version: VERSION,
        request_id: "usb-check".into(),
        expected_generation: 7,
        generation: 7,
        command: Command::UsbDetach {
            attachment: uuid::Uuid::new_v4(),
            generation: 91,
        },
    };
    let mut response = Response {
        version: VERSION,
        request_id: request.request_id.clone(),
        status: Status {
            generation: 7,
            ..Default::default()
        },
        error: None,
        mount_capabilities: None,
        mount_progress: None,
        shutdown: None,
        usb: Some(UsbStatus {
            version: firemage_guest_control_protocol::USB_VERSION,
            available: true,
            reason: None,
            max_devices: 16,
            attachments: vec![],
        }),
    };
    super::response::ensure_valid(&request, &response).unwrap();
    response.status.generation = 91;
    assert!(super::response::ensure_valid(&request, &response).is_err());
    response.status.generation = 7;
    response.usb.as_mut().unwrap().max_devices = 17;
    assert!(super::response::ensure_valid(&request, &response).is_err());
    response.usb = None;
    assert!(super::response::ensure_valid(&request, &response).is_err());
    let status_request = Request {
        command: Command::Status,
        ..request
    };
    super::response::ensure_valid(&status_request, &response).unwrap();
    // Environment pushes are sent at 0/0 and accepted at any guest generation.
    let environment = Request {
        expected_generation: 0,
        generation: 0,
        command: Command::HardwareEnvironment {
            values: Default::default(),
        },
        ..status_request
    };
    response.status.generation = 12;
    super::response::ensure_valid(&environment, &response).unwrap();
}
