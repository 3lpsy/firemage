use super::*;
use firemage_wire::*;

mod method_migration_tests;

async fn fixture() -> (crate::DatabaseConnection, String, String, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let other = crate::add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let vm = crate::insert_vm(
        &db,
        &owner,
        "vm",
        serde_json::json!({"name":"vm"}).to_string(),
        "/tmp/vm.sock".into(),
    )
    .await
    .unwrap()
    .id;
    (db, owner, other, vm)
}

#[tokio::test]
async fn grants_are_revisioned_owner_scoped_and_keep_reservations() {
    let (db, owner, other, vm) = fixture().await;
    let device = insert_hardware_device(
        &db,
        "phone",
        &HardwareIdentity::Usbmuxd {
            udid: "00008030-0011223344556677".into(),
        },
        HardwareLifetime::Durable,
        uuid::Uuid::new_v4(),
    )
    .await
    .unwrap();
    assert!(
        hardware_device(&db, Some(&owner), &device.id)
            .await
            .is_err()
    );
    let mut input = HardwareUpdate {
        revision: 0,
        desired: HardwareGrants {
            grants: vec![HardwareGrant {
                id: uuid::Uuid::new_v4(),
                device: device.id.parse().unwrap(),
                access: HardwareAccess::Usbmuxd,
            }],
            recording: false,
        },
    };
    let endpoints = HardwareEndpoints {
        usbmuxd: Some(23001),
        bluetooth: None,
    };
    assert!(
        update_vm_hardware(&db, &owner, &vm, &input, &endpoints, false)
            .await
            .is_err()
    );
    update_vm_hardware(&db, &owner, &vm, &input, &endpoints, true)
        .await
        .unwrap();
    assert!(hardware_device(&db, Some(&owner), &device.id).await.is_ok());
    assert!(
        hardware_device(&db, Some(&other), &device.id)
            .await
            .is_err()
    );
    assert!(vm_hardware(&db, &other, &vm).await.is_err());
    assert!(delete_hardware_device(&db, &device.id, 1).await.is_err());
    assert!(
        update_vm_hardware(&db, &owner, &vm, &input, &endpoints, true)
            .await
            .is_err()
    );
    assert_eq!(
        allocate_usbmuxd_ids(&db, &owner, &vm, 2).await.unwrap(),
        1..=2
    );
    input.revision = 1;
    input.desired.grants.clear();
    let row = update_vm_hardware(&db, &owner, &vm, &input, &endpoints, false)
        .await
        .unwrap();
    assert_eq!(row.usbmuxd_id_high_water, 2);
    assert_eq!(
        serde_json::from_str::<HardwareEndpoints>(&row.endpoints).unwrap(),
        endpoints
    );
    assert_eq!(
        allocate_usbmuxd_ids(&db, &owner, &vm, 1).await.unwrap(),
        3..=3
    );
    input.revision = 2;
    assert!(
        update_vm_hardware(
            &db,
            &owner,
            &vm,
            &input,
            &HardwareEndpoints::default(),
            true
        )
        .await
        .is_err()
    );
    delete_hardware_device(&db, &device.id, 1).await.unwrap();
}

#[tokio::test]
async fn lifecycle_generations_and_owner_reset_preserve_reservations_without_authority() {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, sea_query::Expr};
    let (db, owner, other, vm) = fixture().await;
    let endpoints = HardwareEndpoints {
        usbmuxd: Some(23002),
        bluetooth: None,
    };
    let input = HardwareUpdate {
        revision: 0,
        desired: HardwareGrants {
            grants: Vec::new(),
            recording: true,
        },
    };
    let row = update_vm_hardware(&db, &owner, &vm, &input, &endpoints, true)
        .await
        .unwrap();
    allocate_usbmuxd_ids(&db, &owner, &vm, 3).await.unwrap();
    let next = begin_hardware_generation(&db, &owner, &vm, row.generation)
        .await
        .unwrap();
    assert!(next.generation > row.generation);
    assert_eq!(next.revision, row.revision);
    assert!(
        begin_hardware_generation(&db, &owner, &vm, row.generation)
            .await
            .is_err()
    );
    firemage_orm::vms::Entity::update_many()
        .col_expr(firemage_orm::vms::Column::OwnerId, Expr::value(&other))
        .filter(firemage_orm::vms::Column::Id.eq(&vm))
        .exec(&db)
        .await
        .unwrap();
    assert!(vm_hardware(&db, &owner, &vm).await.is_err());
    assert_eq!(
        hardware_row(&db, &vm).await.unwrap().unwrap().owner_id,
        owner
    );
    assert!(reset_hardware_owner(&db, &owner, &vm).await.is_err());
    let reset = reset_hardware_owner(&db, &other, &vm).await.unwrap();
    assert_eq!(reset.owner_id, other);
    assert_eq!(reset.usbmuxd_id_high_water, 3);
    assert_eq!(
        serde_json::from_str::<HardwareEndpoints>(&reset.endpoints).unwrap(),
        endpoints
    );
    assert_eq!(
        serde_json::from_str::<HardwareGrants>(&reset.desired).unwrap(),
        HardwareGrants::default()
    );
    assert!(reset.generation > next.generation);
    assert!(reset.revision > next.revision);
}

#[tokio::test]
async fn raw_grants_need_no_endpoint_and_journals_require_current_exact_authority() {
    let (db, owner, other, vm) = fixture().await;
    let device = insert_hardware_device(
        &db,
        "serial-adapter",
        &HardwareIdentity::RawUsb {
            vendor: 1,
            product: 2,
            serial: Some("serial".into()),
            descriptor_sha256: "ab".repeat(32),
            observation: None,
        },
        HardwareLifetime::Durable,
        uuid::Uuid::new_v4(),
    )
    .await
    .unwrap();
    let grant = HardwareGrant {
        id: uuid::Uuid::new_v4(),
        device: device.id.parse().unwrap(),
        access: HardwareAccess::RawUsb,
    };
    let mut input = HardwareUpdate {
        revision: 0,
        desired: HardwareGrants {
            grants: vec![grant.clone()],
            recording: false,
        },
    };
    update_vm_hardware(
        &db,
        &owner,
        &vm,
        &input,
        &HardwareEndpoints::default(),
        true,
    )
    .await
    .unwrap();
    input.revision = 1;
    input.desired.grants[0].access = HardwareAccess::Usbmuxd;
    assert!(
        update_vm_hardware(
            &db,
            &owner,
            &vm,
            &input,
            &HardwareEndpoints {
                usbmuxd: Some(23003),
                bluetooth: None
            },
            true
        )
        .await
        .is_err()
    );
    let id = uuid::Uuid::new_v4();
    let physical = format!("{}:3-1", uuid::Uuid::new_v4());
    let record = serde_json::json!({"host_saved": "state"});
    let lease = |owner| NewUsbLease {
        id,
        physical_key: &physical,
        owner,
        vm: &vm,
        grant: grant.id,
        device: grant.device,
        run: None,
        generation: 7,
        record: &record,
    };
    assert!(insert_usb_lease(&db, lease(&other)).await.is_err());
    insert_usb_lease(&db, lease(&owner)).await.unwrap();
    assert!(insert_usb_lease(&db, lease(&owner)).await.is_err());
    assert!(delete_usb_lease(&db, id, 6).await.is_err());
    update_usb_lease(
        &db,
        id,
        7,
        &record,
        "pending",
        "recovery-pending",
        Some("driver unavailable"),
    )
    .await
    .unwrap();
    assert_eq!(usb_leases(&db).await.unwrap()[0].stage, "recovery-pending");
    assert!(delete_usb_lease(&db, id, 7).await.is_err());
    assert!(
        update_usb_lease(&db, id, 7, &record, "pending", "attached", None)
            .await
            .is_err()
    );
    assert!(
        update_usb_lease(&db, id, 7, &record, "recovery-pending", "attached", None)
            .await
            .is_err()
    );
    update_usb_lease(&db, id, 7, &record, "recovery-pending", "revoked", None)
        .await
        .unwrap();
    delete_usb_lease(&db, id, 7).await.unwrap();
    input.desired.grants.clear();
    update_vm_hardware(
        &db,
        &owner,
        &vm,
        &input,
        &HardwareEndpoints::default(),
        false,
    )
    .await
    .unwrap();
    assert!(insert_usb_lease(&db, lease(&owner)).await.is_err());
}

#[tokio::test]
async fn legacy_usb_names_migrate_without_changing_ids_grants_or_revisions() {
    use firemage_migrations::{Migrator, MigratorTrait};
    use firemage_orm::{hardware_devices, vm_hardware};
    use sea_orm::{ActiveModelTrait, Set};
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    Migrator::up(&db, Some(33)).await.unwrap();
    let owner = crate::add_user(&db, "legacy".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let vm = crate::insert_vm(
        &db,
        &owner,
        "legacy",
        "{\"name\":\"legacy\"}".into(),
        "/unused".into(),
    )
    .await
    .unwrap()
    .id;
    let identity = HardwareIdentity::Usbmuxd {
        udid: "00112233-44556677".into(),
    };
    let device = insert_hardware_device(
        &db,
        "legacy-device",
        &identity,
        HardwareLifetime::Durable,
        uuid::Uuid::new_v4(),
    )
    .await
    .unwrap();
    let mut old_device: hardware_devices::ActiveModel = device.clone().into();
    old_device.identity = Set("{\"kind\":\"ios\",\"udid\":\"00112233-44556677\"}".into());
    old_device.update(&db).await.unwrap();
    let desired = HardwareGrants {
        grants: vec![HardwareGrant {
            id: uuid::Uuid::new_v4(),
            device: device.id.parse().unwrap(),
            access: HardwareAccess::Usbmuxd,
        }],
        recording: true,
    };
    let endpoints = HardwareEndpoints {
        usbmuxd: Some(23004),
        bluetooth: None,
    };
    let row = update_vm_hardware(
        &db,
        &owner,
        &vm,
        &HardwareUpdate {
            revision: 0,
            desired: desired.clone(),
        },
        &endpoints,
        true,
    )
    .await
    .unwrap();
    let mut old_binding: vm_hardware::ActiveModel = row.clone().into();
    old_binding.desired = Set(row.desired.replace("usbmuxd", "ios-device"));
    old_binding.update(&db).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let migrated = hardware_device(&db, None, &device.id).await.unwrap();
    assert_eq!(migrated.identity, serde_json::to_string(&identity).unwrap());
    assert_eq!(migrated.revision, device.revision);
    let migrated = super::vm_hardware(&db, &owner, &vm).await.unwrap().unwrap();
    assert_eq!(migrated.revision, row.revision);
    assert_eq!(migrated.generation, row.generation);
    assert_eq!(
        serde_json::from_str::<HardwareGrants>(&migrated.desired).unwrap(),
        desired
    );
    assert!(
        insert_hardware_device(
            &db,
            "duplicate",
            &identity,
            HardwareLifetime::Durable,
            uuid::Uuid::new_v4()
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn distinct_leases_cannot_share_a_physical_device_or_grant_and_survive_catalog_cleanup() {
    let (db, owner, other, vm) = fixture().await;
    let second_vm = crate::insert_vm(
        &db,
        &other,
        "second",
        "{\"name\":\"second\"}".into(),
        "/unused".into(),
    )
    .await
    .unwrap()
    .id;
    let device = insert_hardware_device(
        &db,
        "raw",
        &HardwareIdentity::RawUsb {
            vendor: 1,
            product: 2,
            serial: Some("serial".into()),
            descriptor_sha256: "ab".repeat(32),
            observation: None,
        },
        HardwareLifetime::Durable,
        uuid::Uuid::new_v4(),
    )
    .await
    .unwrap();
    let first_grant = uuid::Uuid::new_v4();
    let second_grant = uuid::Uuid::new_v4();
    for (vm, owner, grant) in [
        (&vm, &owner, first_grant),
        (&second_vm, &other, second_grant),
    ] {
        update_vm_hardware(
            &db,
            owner,
            vm,
            &HardwareUpdate {
                revision: 0,
                desired: HardwareGrants {
                    grants: vec![HardwareGrant {
                        id: grant,
                        device: device.id.parse().unwrap(),
                        access: HardwareAccess::RawUsb,
                    }],
                    recording: false,
                },
            },
            &HardwareEndpoints::default(),
            true,
        )
        .await
        .unwrap();
    }
    let id = uuid::Uuid::new_v4();
    let physical = format!("{}:3-1", uuid::Uuid::new_v4());
    let other_physical = format!("{}:3-2", uuid::Uuid::new_v4());
    let record = serde_json::json!({"saved": "host observation"});
    insert_usb_lease(
        &db,
        NewUsbLease {
            id,
            physical_key: &physical,
            owner: &owner,
            vm: &vm,
            grant: first_grant,
            device: device.id.parse().unwrap(),
            run: None,
            generation: 1,
            record: &record,
        },
    )
    .await
    .unwrap();
    assert!(
        insert_usb_lease(
            &db,
            NewUsbLease {
                id: uuid::Uuid::new_v4(),
                physical_key: &physical,
                owner: &other,
                vm: &second_vm,
                grant: second_grant,
                device: device.id.parse().unwrap(),
                run: None,
                generation: 1,
                record: &record
            }
        )
        .await
        .is_err()
    );
    assert!(
        insert_usb_lease(
            &db,
            NewUsbLease {
                id: uuid::Uuid::new_v4(),
                physical_key: &other_physical,
                owner: &owner,
                vm: &vm,
                grant: first_grant,
                device: device.id.parse().unwrap(),
                run: None,
                generation: 1,
                record: &record
            }
        )
        .await
        .is_err()
    );
    crate::delete_vm(&db, &owner, &vm).await.unwrap();
    crate::delete_vm(&db, &other, &second_vm).await.unwrap();
    delete_hardware_device(&db, &device.id, 1).await.unwrap();
    assert_eq!(usb_leases(&db).await.unwrap()[0].id, id.to_string());
}
