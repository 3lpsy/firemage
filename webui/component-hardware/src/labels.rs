use firemage_hardware_types::*;

pub fn identity(value: &HardwareIdentity) -> String {
    match value {
        HardwareIdentity::Usbmuxd { udid } => udid.clone(),
        HardwareIdentity::RawUsb {
            vendor,
            product,
            serial,
            ..
        } => {
            let id = format!("{vendor:04x}:{product:04x}");
            serial
                .as_ref()
                .map_or(id.clone(), |serial| format!("{id} · {serial}"))
        }
        HardwareIdentity::Bluetooth { address, .. } => address.clone(),
    }
}

pub fn method(value: HardwareMethod) -> &'static str {
    match value {
        HardwareMethod::RawUsb => "Raw USB",
        HardwareMethod::Usbmuxd => "usbmuxd",
        HardwareMethod::Bluetooth => "Bluetooth",
    }
}

/// Inventory tab route segment, matching the method's wire name.
pub fn method_slug(value: HardwareMethod) -> &'static str {
    match value {
        HardwareMethod::RawUsb => "raw-usb",
        HardwareMethod::Usbmuxd => "usbmuxd",
        HardwareMethod::Bluetooth => "bluetooth",
    }
}

/// Unknown segments, including the former combined `usb` tab, open the first tab.
pub fn method_tab(slug: &str) -> HardwareMethod {
    HardwareMethod::ALL
        .into_iter()
        .find(|method| method_slug(*method) == slug)
        .unwrap_or(HardwareMethod::ALL[0])
}

pub fn method_summary(value: HardwareMethod) -> &'static str {
    match value {
        HardwareMethod::RawUsb => {
            "Attaches a whole USB device to one VM. Host applications and other forwarding lose the device while it is attached."
        }
        HardwareMethod::Usbmuxd => {
            "Forwards selected device services and the pairing record through the host's usbmuxd. The device stays on the host. A device attached as Raw USB is unavailable here."
        }
        HardwareMethod::Bluetooth => {
            "Bluetooth discovery and GATT device access. Host pairing and adapter settings remain on the host."
        }
    }
}

pub fn empty_observations(value: HardwareMethod) -> &'static str {
    match value {
        HardwareMethod::RawUsb => "Connect a USB device to the host, then refresh.",
        HardwareMethod::Usbmuxd => {
            "Connect and trust the device with the host's usbmuxd, then refresh."
        }
        HardwareMethod::Bluetooth => {
            "No observed devices. Start discovery to scan the configured adapters."
        }
    }
}

pub fn default_access(value: &HardwareIdentity) -> HardwareAccess {
    match value.method() {
        HardwareMethod::RawUsb => HardwareAccess::RawUsb,
        HardwareMethod::Usbmuxd => HardwareAccess::Usbmuxd,
        HardwareMethod::Bluetooth => HardwareAccess::Observe,
    }
}

pub fn access(value: HardwareAccess) -> &'static str {
    match value {
        HardwareAccess::RawUsb => "Raw USB",
        HardwareAccess::Usbmuxd => "usbmuxd",
        HardwareAccess::Observe => "Observe",
        HardwareAccess::Device => "Device access",
    }
}

pub fn access_value(value: HardwareAccess) -> &'static str {
    match value {
        HardwareAccess::RawUsb => "raw-usb",
        HardwareAccess::Usbmuxd => "usbmuxd",
        HardwareAccess::Observe => "observe",
        HardwareAccess::Device => "device",
    }
}

pub fn parse_access(value: &str) -> Result<HardwareAccess, String> {
    match value {
        "raw-usb" => Ok(HardwareAccess::RawUsb),
        "usbmuxd" => Ok(HardwareAccess::Usbmuxd),
        "observe" => Ok(HardwareAccess::Observe),
        "device" => Ok(HardwareAccess::Device),
        _ => Err("Choose a supported access profile.".into()),
    }
}

pub fn state(value: HardwareState) -> &'static str {
    match value {
        HardwareState::Disabled => "Disabled",
        HardwareState::Present => "Present",
        HardwareState::Unavailable => "Unavailable",
        HardwareState::Busy => "Busy",
        HardwareState::Expired => "Expired",
    }
}

pub fn state_class(value: HardwareState) -> &'static str {
    match value {
        HardwareState::Present => "running",
        HardwareState::Busy => "paused",
        HardwareState::Unavailable => "failed",
        HardwareState::Disabled | HardwareState::Expired => "stopped",
    }
}

pub fn disclosure(value: HardwareAccess) -> &'static str {
    match value {
        HardwareAccess::RawUsb => {
            "Gives this VM exclusive access to the whole USB device. Host applications and other VMs lose access until it is detached. Safely unmount storage in the guest before revoking access."
        }
        HardwareAccess::Usbmuxd => {
            "Allows control of this device and access to its pairing credentials. Revoking access closes connections; it cannot erase credentials already copied by the guest."
        }
        HardwareAccess::Observe => {
            "Allows discovery and device metadata. Device connections and GATT reads, writes and notifications stay blocked."
        }
        HardwareAccess::Device => {
            "Allows connections and GATT reads, writes and notifications for this device. Host pairing and adapter settings stay under host control."
        }
    }
}

pub fn lifetime(value: HardwareLifetime) -> &'static str {
    match value {
        HardwareLifetime::Durable => "Persistent grant",
        HardwareLifetime::Temporary => {
            "Temporary: expires when this device disappears or the hardware backend restarts."
        }
    }
}
