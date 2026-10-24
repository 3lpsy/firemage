use firemage_migrations::{Migrator, MigratorTrait};
use firemage_orm::{hardware_devices, hardware_events, vm_hardware};
use firemage_wire::*;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};
use serde_json::{Value, json};

/// A schema-35 database with one VM; rows are then written in the 0.20 shape.
async fn legacy_database() -> (DatabaseConnection, String, String) {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    Migrator::up(&db, Some(35)).await.unwrap();
    let owner = crate::add_user(&db, "legacy".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let vm = crate::insert_vm(
        &db,
        &owner,
        "legacy",
        json!({"name":"legacy"}).to_string(),
        "/unused".into(),
    )
    .await
    .unwrap()
    .id;
    (db, owner, vm)
}

async fn insert_binding(db: &DatabaseConnection, owner: &str, vm: &str, endpoints: Value) {
    vm_hardware::ActiveModel {
        vm_id: Set(vm.into()),
        owner_id: Set(owner.into()),
        desired: Set(serde_json::to_string(&HardwareGrants::default()).unwrap()),
        endpoints: Set(endpoints.to_string()),
        revision: Set(3),
        generation: Set(5),
        usbmuxd_id_high_water: Set(2),
        pending: Set(false),
        error: Set(None),
        updated_at_ms: Set(0),
    }
    .insert(db)
    .await
    .unwrap();
}

/// An event and its 0.20 detail document, which named the combined backend.
fn event(vm: &str, method: HardwareMethod, order: i64) -> (HardwareEvent, Value) {
    let event = HardwareEvent {
        id: uuid::Uuid::new_v4(),
        vm_id: vm.parse().unwrap(),
        run_id: None,
        device_id: None,
        generation: 1,
        method,
        operation: HardwareOperation::Connect,
        port: None,
        verdict: HardwareVerdict::Allowed,
        started_at_ms: order,
        duration_ms: 0,
        bytes_up: 0,
        bytes_down: 0,
        raw_usb: (method == HardwareMethod::RawUsb).then(RawUsbTransfers::default),
    };
    let mut legacy = serde_json::to_value(&event).unwrap();
    let object = legacy.as_object_mut().unwrap();
    object.remove("method");
    let backend = match method {
        HardwareMethod::Bluetooth => "bluetooth",
        _ => "usb",
    };
    object.insert("backend".into(), backend.into());
    (event, legacy)
}

fn event_row(owner: &str, event: &HardwareEvent, detail: String) -> hardware_events::ActiveModel {
    hardware_events::ActiveModel {
        event_id: Set(event.id.to_string()),
        owner_id: Set(owner.into()),
        vm_id: Set(event.vm_id.to_string()),
        detail: Set(detail),
        ..Default::default()
    }
}

async fn details(db: &DatabaseConnection) -> Vec<String> {
    let mut rows = hardware_events::Entity::find().all(db).await.unwrap();
    rows.sort_by_key(|row| row.id);
    rows.into_iter().map(|row| row.detail).collect()
}

#[tokio::test]
async fn method_names_migrate_and_roll_back_without_changing_ids_or_ports() {
    let (db, owner, vm) = legacy_database().await;
    let identities = [
        (
            HardwareIdentity::Usbmuxd {
                udid: "00112233-44556677".into(),
            },
            "\"usb\"",
        ),
        (
            HardwareIdentity::RawUsb {
                vendor: 1,
                product: 2,
                serial: Some("serial".into()),
                descriptor_sha256: "ab".repeat(32),
                observation: None,
            },
            "\"usb\"",
        ),
        (
            HardwareIdentity::Bluetooth {
                adapter: "AA:BB:CC:DD:EE:01".into(),
                address: "AA:BB:CC:DD:EE:02".into(),
                address_type: BluetoothAddressType::Public,
            },
            "\"bluetooth\"",
        ),
    ];
    let mut devices = Vec::new();
    for (index, (identity, legacy)) in identities.iter().enumerate() {
        let row = hardware_devices::ActiveModel {
            id: Set(uuid::Uuid::new_v4().to_string()),
            alias: Set(format!("device-{index}")),
            method: Set((*legacy).into()),
            identity: Set(serde_json::to_string(identity).unwrap()),
            lifetime: Set(serde_json::to_string(&HardwareLifetime::Durable).unwrap()),
            observation: Set(uuid::Uuid::new_v4().to_string()),
            revision: Set(4),
            created_at_ms: Set(0),
            updated_at_ms: Set(0),
        };
        devices.push(row.insert(&db).await.unwrap());
    }
    insert_binding(&db, &owner, &vm, json!({"usb": 23004, "bluetooth": null})).await;
    let methods = [
        HardwareMethod::Usbmuxd,
        HardwareMethod::RawUsb,
        HardwareMethod::Bluetooth,
    ];
    let (events, legacy): (Vec<_>, Vec<_>) = methods
        .into_iter()
        .enumerate()
        .map(|(order, method)| event(&vm, method, order as i64))
        .unzip();
    for (event, detail) in events.iter().zip(&legacy) {
        event_row(&owner, event, detail.to_string())
            .insert(&db)
            .await
            .unwrap();
    }
    // A row already written by this release must be skipped unchanged.
    let (current, _) = event(&vm, HardwareMethod::Usbmuxd, 3);
    let current_detail = serde_json::to_string(&current).unwrap();
    event_row(&owner, &current, current_detail.clone())
        .insert(&db)
        .await
        .unwrap();

    Migrator::up(&db, Some(1)).await.unwrap();
    for (device, (identity, _)) in devices.iter().zip(&identities) {
        let migrated = crate::hardware_device(&db, None, &device.id).await.unwrap();
        assert_eq!(
            migrated.method,
            serde_json::to_string(&identity.method()).unwrap()
        );
        assert_eq!(migrated.revision, device.revision);
    }
    let binding = crate::vm_hardware(&db, &owner, &vm).await.unwrap().unwrap();
    assert_eq!((binding.revision, binding.generation), (3, 5));
    assert_eq!(
        serde_json::from_str::<Value>(&binding.endpoints).unwrap(),
        json!({"usbmuxd": 23004, "bluetooth": null})
    );
    let filter = HardwareEventFilter {
        vm: vm.parse().ok(),
        ..Default::default()
    };
    let mut page = crate::hardware_events(&db, &owner, &filter)
        .await
        .unwrap()
        .events;
    page.reverse();
    assert_eq!(page[..3], events[..]);
    assert_eq!(details(&db).await[3], current_detail);

    Migrator::down(&db, Some(1)).await.unwrap();
    for (device, (_, legacy)) in devices.iter().zip(&identities) {
        let row = hardware_devices::Entity::find_by_id(device.id.clone())
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.method, *legacy);
    }
    let binding = vm_hardware::Entity::find_by_id(vm.clone())
        .one(&db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&binding.endpoints).unwrap(),
        json!({"usb": 23004, "bluetooth": null})
    );
    let rolled_back: Vec<Value> = details(&db)
        .await
        .iter()
        .map(|detail| serde_json::from_str(detail).unwrap())
        .collect();
    assert_eq!(rolled_back[..3], legacy[..]);
}

#[tokio::test]
async fn event_rewrites_continue_past_the_first_page() {
    let (db, owner, vm) = legacy_database().await;
    let rows: Vec<_> = (0..501)
        .map(|order| {
            let method = if order % 2 == 0 {
                HardwareMethod::Usbmuxd
            } else {
                HardwareMethod::RawUsb
            };
            let (event, legacy) = event(&vm, method, order);
            event_row(&owner, &event, legacy.to_string())
        })
        .collect();
    hardware_events::Entity::insert_many(rows)
        .exec(&db)
        .await
        .unwrap();
    Migrator::up(&db, None).await.unwrap();
    let migrated: Vec<HardwareEvent> = details(&db)
        .await
        .iter()
        .map(|detail| serde_json::from_str(detail).unwrap())
        .collect();
    assert_eq!(migrated.len(), 501);
    assert_eq!(migrated[500].method, HardwareMethod::Usbmuxd);
    assert_eq!(migrated[499].method, HardwareMethod::RawUsb);
}

#[tokio::test]
async fn ambiguous_endpoint_documents_stop_the_upgrade() {
    let (db, owner, vm) = legacy_database().await;
    insert_binding(&db, &owner, &vm, json!({"usb": 23004, "usbmuxd": 23005})).await;
    let error = Migrator::up(&db, None).await.unwrap_err();
    assert!(error.to_string().contains("both usb and usbmuxd"));
}
