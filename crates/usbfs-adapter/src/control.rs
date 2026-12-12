use crate::abi::{self, Device};
use anyhow::{Result, ensure};
use firemage_usbip_protocol::{DescriptorLayout, LayoutObservation};

pub(crate) fn claim(device: &Device, observed: &LayoutObservation) -> Result<()> {
    for &(interface, _) in &observed.alternates {
        ensure!(interface < 64, "USBFS supports interface numbers below 64");
        device.value(abi::CLAIM, u32::from(interface))?;
    }
    Ok(())
}

// Special controls must update host cached endpoints; never fall back to a raw request on failure.
pub(crate) fn special(
    device: &Device,
    layout: &DescriptorLayout,
    observed: &LayoutObservation,
    frame: &[u8],
) -> Result<Option<i32>> {
    if crate::framing::number(frame, 16)? != 0 {
        return Ok(None);
    }
    let setup = &frame[40..48];
    let value = u16::from_le_bytes([setup[2], setup[3]]);
    let index = u16::from_le_bytes([setup[4], setup[5]]);
    match (setup[0], setup[1]) {
        (0, 9) => {
            for &(interface, _) in &observed.alternates {
                device.value(abi::RELEASE, u32::from(interface))?;
            }
            let next = layout.expected_layout(value as u8, &[])?;
            ensure!(
                next.alternates.iter().all(|(interface, _)| *interface < 64),
                "USBFS configuration exceeds interface limit"
            );
            device.value(abi::SET_CONFIGURATION, u32::from(value))?;
            claim(device, &next)?;
        }
        (1, 11) => {
            let mut arguments = [u32::from(index), u32::from(value)];
            device.ioctl(abi::SET_INTERFACE, arguments.as_mut_ptr().cast())?;
        }
        (0x23, 3) if value == 4 => {
            device.ioctl(abi::RESET, std::ptr::null_mut())?;
            claim(device, observed)?;
        }
        (2, 1) if value == 0 => {
            return Ok(Some(
                match device.value(abi::CLEAR_HALT, u32::from(index)) {
                    Ok(()) => 0,
                    Err(error) => -error.raw_os_error().unwrap_or(libc::EIO),
                },
            ));
        }
        _ => return Ok(None),
    }
    Ok(Some(0))
}
