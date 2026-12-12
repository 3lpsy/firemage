use firemage_guest_control_protocol::UsbSpeed;
use std::{collections::BTreeMap, io};

pub(super) const FREE: u32 = 4;
pub(super) const CONNECTING: u32 = 5;
pub(super) const ATTACHED: u32 = 6;

#[derive(Clone, Debug)]
pub(super) struct Port {
    pub(super) number: u32,
    pub(super) superspeed: bool,
    pub(super) state: u32,
    pub(super) devid: u32,
    pub(super) child_absent: bool,
}

impl Port {
    pub(super) fn is_available(&self) -> bool {
        self.state == FREE && self.child_absent
    }

    pub(super) fn is_compatible(&self, speed: UsbSpeed) -> bool {
        self.superspeed == matches!(speed, UsbSpeed::Super | UsbSpeed::SuperPlus)
    }
}

// Kernel status files use global port numbers across all controllers and separate HS/SS rows.
pub(super) fn parse(text: &str) -> io::Result<BTreeMap<u32, Port>> {
    let invalid = || io::Error::other("invalid USB/IP VHCI port status");
    let mut lines = text.lines();
    let header: Vec<_> = lines
        .next()
        .ok_or_else(invalid)?
        .split_whitespace()
        .collect();
    if header != ["hub", "port", "sta", "spd", "dev", "sockfd", "local_busid"] {
        return Err(invalid());
    }
    let mut ports = BTreeMap::new();
    for line in lines {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() != 7 || ports.len() >= 4096 {
            return Err(invalid());
        }
        let superspeed = match fields[0] {
            "hs" => false,
            "ss" => true,
            _ => return Err(invalid()),
        };
        let number: u32 = fields[1].parse().map_err(|_| invalid())?;
        let state: u32 = fields[2].parse().map_err(|_| invalid())?;
        let speed: u32 = fields[3].parse().map_err(|_| invalid())?;
        let devid = u32::from_str_radix(fields[4], 16).map_err(|_| invalid())?;
        if number >= 4096
            || !(4..=7).contains(&state)
            || speed > 6
            || ports
                .insert(
                    number,
                    Port {
                        number,
                        superspeed,
                        state,
                        devid,
                        child_absent: false,
                    },
                )
                .is_some()
        {
            return Err(invalid());
        }
    }
    if ports.is_empty() {
        return Err(invalid());
    }
    Ok(ports)
}
