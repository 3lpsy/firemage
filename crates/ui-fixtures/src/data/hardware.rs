use firemage_wire::{
    BluetoothAddressType, HardwareAccess, HardwareCapability, HardwareDevice, HardwareEndpoints,
    HardwareEvent, HardwareEventPage, HardwareGrant, HardwareGrants, HardwareHostEndpoint,
    HardwareIdentity, HardwareInventory, HardwareLifetime, HardwareMethod, HardwareObservation,
    HardwareOperation, HardwareState, HardwareValueSource, HardwareVerdict, HardwareVmReference,
    VmHardware,
};

use super::session::{
    CLOCK_EPOCH_MS, DEMO_HW_BLE_UUID, DEMO_HW_EVENT_UUID, DEMO_HW_GRANT_UUID, DEMO_HW_IOS_UUID,
    DEMO_HW_OBS_UUID, DEMO_HW_USB_UUID, DEMO_VM_UUID,
};

pub fn demo_hardware_devices() -> Vec<HardwareDevice> {
    vec![
        HardwareDevice {
            id: DEMO_HW_USB_UUID,
            revision: 1,
            alias: "debug-probe".to_owned(),
            identity: HardwareIdentity::RawUsb {
                vendor: 0x1d6b,
                product: 0x0104,
                serial: Some("FIXTURE-USB-0001".to_owned()),
                descriptor_sha256:
                    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
                observation: None,
            },
            lifetime: HardwareLifetime::Durable,
            state: HardwareState::Present,
            attachments: vec![HardwareVmReference {
                vm_id: DEMO_VM_UUID,
                vm_name: "sandbox-worker".to_owned(),
                access: HardwareAccess::RawUsb,
            }],
            active_connections: 1,
            bytes_up: 16_384,
            bytes_down: 65_536,
            error: None,
        },
        HardwareDevice {
            id: DEMO_HW_IOS_UUID,
            revision: 1,
            alias: "test-phone".to_owned(),
            identity: HardwareIdentity::Usbmuxd {
                udid: "00008110-0011223344556677".to_owned(),
            },
            lifetime: HardwareLifetime::Durable,
            state: HardwareState::Present,
            attachments: Vec::new(),
            active_connections: 0,
            bytes_up: 0,
            bytes_down: 0,
            error: None,
        },
        HardwareDevice {
            id: DEMO_HW_BLE_UUID,
            revision: 1,
            alias: "sensor-beacon".to_owned(),
            identity: HardwareIdentity::Bluetooth {
                adapter: "AA:BB:CC:00:00:01".to_owned(),
                address: "AA:BB:CC:00:00:02".to_owned(),
                address_type: BluetoothAddressType::Public,
            },
            lifetime: HardwareLifetime::Durable,
            state: HardwareState::Present,
            attachments: Vec::new(),
            active_connections: 0,
            bytes_up: 0,
            bytes_down: 0,
            error: None,
        },
    ]
}

pub fn demo_hardware_inventory() -> HardwareInventory {
    HardwareInventory {
        capabilities: vec![
            HardwareCapability {
                method: HardwareMethod::RawUsb,
                state: HardwareState::Present,
                reason: None,
                host: Some(HardwareHostEndpoint {
                    socket: "/run/firemage/usbip.sock".to_owned(),
                    peer_uid: Some(0),
                    peer_uid_source: HardwareValueSource::Configured,
                    adapters: None,
                    adapters_source: None,
                    error: None,
                }),
            },
            HardwareCapability {
                method: HardwareMethod::Usbmuxd,
                state: HardwareState::Present,
                reason: None,
                host: Some(HardwareHostEndpoint {
                    socket: "/var/run/usbmuxd".to_owned(),
                    peer_uid: Some(0),
                    peer_uid_source: HardwareValueSource::Discovered,
                    adapters: None,
                    adapters_source: None,
                    error: None,
                }),
            },
            HardwareCapability {
                method: HardwareMethod::Bluetooth,
                state: HardwareState::Present,
                reason: None,
                host: Some(HardwareHostEndpoint {
                    socket: "/run/dbus/system_bus_socket".to_owned(),
                    peer_uid: Some(0),
                    peer_uid_source: HardwareValueSource::Discovered,
                    adapters: Some(vec!["hci0".to_owned()]),
                    adapters_source: Some(HardwareValueSource::Discovered),
                    error: None,
                }),
            },
        ],
        devices: demo_hardware_devices(),
        observations: vec![HardwareObservation {
            id: DEMO_HW_OBS_UUID,
            revision: 1,
            identity: HardwareIdentity::RawUsb {
                vendor: 0x0483,
                product: 0x3748,
                serial: Some("FIXTURE-OBS-0002".to_owned()),
                descriptor_sha256:
                    "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210".to_owned(),
                observation: Some(DEMO_HW_OBS_UUID),
            },
            name: "ST-LINK Debug Adapter".to_owned(),
            lifetime: HardwareLifetime::Durable,
        }],
    }
}

pub fn empty_hardware_inventory() -> HardwareInventory {
    HardwareInventory {
        capabilities: vec![
            HardwareCapability {
                method: HardwareMethod::RawUsb,
                state: HardwareState::Disabled,
                reason: Some("Disabled in host configuration".to_owned()),
                host: None,
            },
            HardwareCapability {
                method: HardwareMethod::Usbmuxd,
                state: HardwareState::Disabled,
                reason: Some("Disabled in host configuration".to_owned()),
                host: None,
            },
            HardwareCapability {
                method: HardwareMethod::Bluetooth,
                state: HardwareState::Disabled,
                reason: Some("Disabled in host configuration".to_owned()),
                host: None,
            },
        ],
        devices: Vec::new(),
        observations: Vec::new(),
    }
}

pub fn demo_vm_hardware() -> VmHardware {
    VmHardware {
        vm_id: DEMO_VM_UUID,
        revision: 1,
        desired: HardwareGrants {
            grants: vec![HardwareGrant {
                id: DEMO_HW_GRANT_UUID,
                device: DEMO_HW_USB_UUID,
                access: HardwareAccess::RawUsb,
            }],
            recording: true,
        },
        endpoints: HardwareEndpoints::default(),
        devices: demo_hardware_devices().into_iter().take(1).collect(),
        active_connections: 1,
        bytes_up: 16_384,
        bytes_down: 65_536,
        pending: false,
        error: None,
        raw_usb: Some(HardwareCapability {
            method: HardwareMethod::RawUsb,
            state: HardwareState::Present,
            reason: None,
            host: None,
        }),
    }
}

pub fn demo_hardware_events() -> HardwareEventPage {
    HardwareEventPage {
        events: vec![HardwareEvent {
            id: DEMO_HW_EVENT_UUID,
            vm_id: DEMO_VM_UUID,
            run_id: None,
            device_id: Some(DEMO_HW_USB_UUID),
            generation: 1,
            method: HardwareMethod::RawUsb,
            operation: HardwareOperation::Attach,
            port: None,
            verdict: HardwareVerdict::Allowed,
            started_at_ms: CLOCK_EPOCH_MS - 120_000,
            duration_ms: 42,
            bytes_up: 16_384,
            bytes_down: 65_536,
            raw_usb: None,
        }],
        next_cursor: None,
    }
}
