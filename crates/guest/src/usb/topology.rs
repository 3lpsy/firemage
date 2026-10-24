use super::{ports::Port, sysfs::Directory};
use std::{collections::BTreeMap, io};

// VHCI marks a transport free before USB core finishes removing its old child and driver URBs.
pub(super) fn available(
    platform: &Directory,
    ports: &mut BTreeMap<u32, Port>,
    per_controller: usize,
) -> io::Result<()> {
    if per_controller == 0 || !per_controller.is_multiple_of(2) {
        return Err(invalid());
    }
    let per_hub = per_controller / 2;
    for controller in 0..ports.len() / per_controller {
        let directory = platform.child(&format!("vhci_hcd.{controller}"))?;
        let hubs = hubs(&directory, per_hub)?;
        for local in 0..per_controller {
            let number = (controller * per_controller + local) as u32;
            let port = ports.get_mut(&number).ok_or_else(invalid)?;
            let superspeed = local >= per_hub;
            if port.superspeed != superspeed {
                return Err(invalid());
            }
            let hub = hubs.get(&superspeed).ok_or_else(invalid)?;
            port.child_absent =
                hub.directory
                    .is_absent(&format!("{}-{}", hub.bus, local % per_hub + 1))?;
        }
    }
    Ok(())
}

struct Hub {
    bus: u32,
    directory: Directory,
}

fn hubs(controller: &Directory, per_hub: usize) -> io::Result<BTreeMap<bool, Hub>> {
    let mut hubs = BTreeMap::new();
    for name in controller.names()? {
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(number) = name.strip_prefix("usb").filter(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        }) else {
            continue;
        };
        let bus: u32 = number.parse().map_err(|_| invalid())?;
        if bus == 0 || name != format!("usb{bus}") {
            return Err(invalid());
        }
        let directory = controller.child(name)?;
        if directory.read("busnum", 32)?.trim() != bus.to_string()
            || directory.read("maxchild", 32)?.trim() != per_hub.to_string()
        {
            return Err(invalid());
        }
        let superspeed = match directory.read("speed", 32)?.trim() {
            "480" => false,
            "5000" | "10000" | "20000" => true,
            _ => return Err(invalid()),
        };
        if hubs.insert(superspeed, Hub { bus, directory }).is_some() {
            return Err(invalid());
        }
    }
    if hubs.len() != 2 {
        return Err(invalid());
    }
    Ok(hubs)
}

fn invalid() -> io::Error {
    io::Error::other("invalid USB/IP VHCI root hub topology")
}
