use dioxus::prelude::*;
use firemage_hardware_types::{HardwareAccess, HardwareState, VmHardware};
use firemage_webui_component_controls::is_vm_stopped;
use serde_json::Value;

pub(crate) fn is_grant_supported(vm: &Value, status: &VmHardware, access: HardwareAccess) -> bool {
    if !vm["spec"]["socket"].is_null() {
        return false;
    }
    if access.is_network_service() {
        return vm["spec"]["network"].is_object();
    }
    is_vm_stopped(vm)
        || status
            .raw_usb
            .as_ref()
            .is_some_and(|row| row.state == HardwareState::Present)
}

#[component]
pub(crate) fn RawUsbHint(vm: Value, status: VmHardware) -> Element {
    let capability = status.raw_usb.as_ref();
    let available = capability.is_some_and(|row| row.state == HardwareState::Present);
    rsx! {
        p { class: "small muted", "data-update-field": "raw-usb",
            if is_vm_stopped(&vm) {
                "Applies on next start. Raw USB requires a kernel with VHCI support and the device's guest driver."
            } else if available {
                "Applies now. Raw USB can be attached and removed without a VM restart."
            } else if capability.is_some_and(|row| row.state == HardwareState::Disabled) {
                "Raw USB is disabled on the host. Enabling it requires a host service restart."
            } else if capability.is_none() {
                "Raw USB support is unknown. Refresh current access before attaching a device."
            } else {
                "Raw USB is unavailable for this VM."
            }
            if !available && let Some(reason) = capability.and_then(|row| row.reason.as_deref()) {
                " {reason}"
            }
        }
    }
}
