use super::{command::Command, resolve::is_observation};
use clap::Parser;
use firemage_wire::{
    BluetoothAddressType, HardwareIdentity, HardwareLifetime, HardwareObservation,
};

#[derive(Parser)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[test]
fn hardware_arguments_require_explicit_access_and_bounded_history() {
    assert!(Arguments::try_parse_from(["hardware", "grant", "phone", "--vm", "lab"]).is_err());
    assert!(
        Arguments::try_parse_from([
            "hardware", "grant", "phone", "--vm", "lab", "--access", "root"
        ])
        .is_err()
    );
    assert!(
        Arguments::try_parse_from([
            "hardware",
            "grant",
            "phone",
            "--vm",
            "lab",
            "--access",
            "ios-device"
        ])
        .is_ok()
    );
    assert!(Arguments::try_parse_from(["hardware", "events", "--run", "latest"]).is_err());
    assert!(Arguments::try_parse_from(["hardware", "events", "--limit", "501"]).is_err());
    assert!(Arguments::try_parse_from(["hardware", "events", "--before", "0"]).is_err());
    assert!(
        Arguments::try_parse_from([
            "hardware", "events", "--vm", "lab", "--run", "latest", "--limit", "50"
        ])
        .is_ok()
    );
}

#[test]
fn direct_identity_selection_requires_durable_exact_device_identity() {
    let mut observation = HardwareObservation {
        id: uuid::Uuid::new_v4(),
        revision: 1,
        identity: HardwareIdentity::Bluetooth {
            adapter: "AA:BB:CC:DD:EE:01".into(),
            address: "AA:BB:CC:DD:EE:02".into(),
            address_type: BluetoothAddressType::Random,
        },
        name: "sensor".into(),
        lifetime: HardwareLifetime::Temporary,
    };
    let selector = "AA:BB:CC:DD:EE:01/AA:BB:CC:DD:EE:02";
    assert!(!is_observation(&observation, selector, true));
    observation.lifetime = HardwareLifetime::Durable;
    assert!(is_observation(&observation, selector, true));
    assert!(!is_observation(&observation, selector, false));
    assert!(!is_observation(&observation, "AA:BB:CC:DD:EE:02", true));
    assert!(!is_observation(
        &observation,
        "AA:BB:CC:DD:EE:03/AA:BB:CC:DD:EE:02",
        true
    ));
    assert!(is_observation(
        &observation,
        &observation.id.to_string(),
        false
    ));
    observation.identity = HardwareIdentity::RawUsb {
        vendor: 0x1d6b,
        product: 0x0104,
        serial: Some("literal:serial".into()),
        descriptor_sha256: "ab".repeat(32),
        observation: None,
    };
    assert!(is_observation(
        &observation,
        "usb:1D6B:0104:literal:serial",
        true
    ));
    assert!(!is_observation(&observation, "usb:1d6b:0104", true));
    assert!(!is_observation(&observation, "usb:1d6b:0104:*", true));
    observation.lifetime = HardwareLifetime::Temporary;
    assert!(!is_observation(
        &observation,
        "usb:1d6b:0104:literal:serial",
        true
    ));
}
