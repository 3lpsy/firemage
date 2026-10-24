use crate::{labels, prerequisites::is_grant_supported};
use firemage_hardware_types::{HardwareAccess, HardwareMethod, VmHardware};
use serde_json::json;

#[test]
fn inventory_tabs_route_by_method_and_default_to_raw_usb() {
    for method in HardwareMethod::ALL {
        assert_eq!(labels::method_tab(labels::method_slug(method)), method);
        assert_eq!(
            serde_json::to_value(method).unwrap(),
            labels::method_slug(method)
        );
    }
    assert_eq!(HardwareMethod::ALL[0], HardwareMethod::RawUsb);
    for slug in ["", "usb", "unknown"] {
        assert_eq!(labels::method_tab(slug), HardwareMethod::RawUsb);
    }
}

#[test]
fn raw_usb_prerequisites_do_not_require_network_or_block_stopped_configuration() {
    let mut vm = json!({"state":"defined","spec":{"network":null,"socket":null}});
    let mut status: VmHardware = serde_json::from_value(json!({
        "vm_id":"00000000-0000-4000-8000-000000000001","revision":0,
        "desired":{"grants":[],"recording":false},"endpoints":{"usbmuxd":null,"bluetooth":null},
        "devices":[],"active_connections":0,"bytes_up":0,"bytes_down":0,"pending":false,"error":null
    }))
    .unwrap();
    assert!(is_grant_supported(&vm, &status, HardwareAccess::RawUsb));
    assert!(!is_grant_supported(&vm, &status, HardwareAccess::Usbmuxd));
    assert!(!is_grant_supported(&vm, &status, HardwareAccess::Observe));

    vm["state"] = json!("running");
    assert!(!is_grant_supported(&vm, &status, HardwareAccess::RawUsb));
    status.raw_usb = Some(
        serde_json::from_value(json!({
            "method":"raw-usb","state":"present","reason":null
        }))
        .unwrap(),
    );
    assert!(is_grant_supported(&vm, &status, HardwareAccess::RawUsb));
    vm["spec"]["network"] = json!({"network":"example"});
    assert!(is_grant_supported(&vm, &status, HardwareAccess::Usbmuxd));
    assert!(is_grant_supported(&vm, &status, HardwareAccess::Device));
    vm["spec"]["socket"] = json!("/run/external-vm.socket");
    for access in [
        HardwareAccess::RawUsb,
        HardwareAccess::Usbmuxd,
        HardwareAccess::Device,
    ] {
        assert!(!is_grant_supported(&vm, &status, access));
    }
}
