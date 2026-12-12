use crate::Runtime;
use firemage_wire::{HardwareMethod, HardwareValueSource};

#[tokio::test]
async fn only_administrators_see_the_host_socket_identity() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let admin = firemage_queries::add_user(&db, "admin".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let owner = firemage_queries::add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let socket = directory.path().join("absent-usbmuxd");
    let hardware = serde_json::json!({"uid": 1000, "gid": 1000, "usbmuxd": {"socket": socket}});
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            hardware: Some(serde_json::from_value(hardware).unwrap()),
            ..Default::default()
        },
    );
    let usbmuxd = |inventory: firemage_wire::HardwareInventory| {
        inventory
            .capabilities
            .into_iter()
            .find(|row| row.method == HardwareMethod::Usbmuxd)
            .unwrap()
    };
    let actor = runtime.hardware().hardware_actor(&admin).await.unwrap();
    let host = usbmuxd(runtime.hardware().hardware_inventory(&actor).await.unwrap())
        .host
        .unwrap();
    assert_eq!(host.socket, socket.display().to_string());
    assert_eq!(host.peer_uid_source, HardwareValueSource::Discovered);
    assert!(host.peer_uid.is_none() && host.error.is_some(), "{host:?}");
    let actor = runtime.hardware().hardware_actor(&owner).await.unwrap();
    let capability = usbmuxd(runtime.hardware().hardware_inventory(&actor).await.unwrap());
    assert!(capability.host.is_none());
    runtime.hardware().shutdown_hardware().await;
}
