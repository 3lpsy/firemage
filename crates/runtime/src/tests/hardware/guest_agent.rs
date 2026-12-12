use super::*;

#[tokio::test]
async fn raw_usb_requires_resident_agent_at_grant_and_spec_edit() {
    let (_dir, runtime, admin, owner, _) = fixture().await;
    let vm = vm(&runtime, &owner, "raw-agent").await;
    let actor = runtime.hardware().hardware_actor(&admin).await.unwrap();
    let device = firemage_queries::insert_hardware_device(
        &runtime.db,
        "raw-device",
        &HardwareIdentity::RawUsb {
            vendor: 1,
            product: 2,
            serial: Some("fixture".into()),
            descriptor_sha256: "a".repeat(64),
            observation: None,
        },
        HardwareLifetime::Durable,
        uuid::Uuid::new_v4(),
    )
    .await
    .unwrap();
    let input = HardwareUpdate {
        revision: 0,
        desired: HardwareGrants {
            grants: vec![HardwareGrant {
                id: uuid::Uuid::new_v4(),
                device: device.id.parse().unwrap(),
                access: HardwareAccess::RawUsb,
            }],
            recording: false,
        },
    };
    let error = runtime
        .hardware()
        .update_hardware(&actor, &vm.id, input.clone())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Enable Guest agent"), "{error}");
    assert!(
        firemage_queries::hardware_row(&runtime.db, &vm.id)
            .await
            .unwrap()
            .is_none()
    );

    firemage_queries::update_vm_hardware(
        &runtime.db,
        &owner,
        &vm.id,
        &input,
        &HardwareEndpoints::default(),
        true,
    )
    .await
    .unwrap();
    let mut spec: VmSpec = serde_json::from_value(json!({"name":"raw-agent"})).unwrap();
    let error = runtime
        .hardware()
        .ensure_hardware_spec(&vm.id, &owner, &spec)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("remove the raw USB grants"),
        "{error}"
    );
    spec.guest_agent = true;
    runtime
        .hardware()
        .ensure_hardware_spec(&vm.id, &owner, &spec)
        .await
        .unwrap();
    // A legacy broken grant must remain removable without first installing a helper.
    runtime
        .hardware()
        .update_hardware(
            &actor,
            &vm.id,
            HardwareUpdate {
                revision: 1,
                desired: HardwareGrants::default(),
            },
        )
        .await
        .unwrap();
    spec.guest_agent = false;
    runtime
        .hardware()
        .ensure_hardware_spec(&vm.id, &owner, &spec)
        .await
        .unwrap();
}
