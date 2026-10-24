use crate::directory::Directory;
use anyhow::{Result, ensure};
use firemage_usbip_protocol::{EndpointObservation, LayoutObservation, TransferType};

pub(crate) fn read(device: &Directory, bus_id: &str) -> Result<LayoutObservation> {
    Ok(collect(device, bus_id, false)?.0)
}

pub(crate) fn read_usbfs(
    device: &Directory,
    bus_id: &str,
) -> Result<firemage_usbfs_adapter::UsbfsLayout> {
    let (observed, intervals) = collect(device, bus_id, true)?;
    Ok(firemage_usbfs_adapter::UsbfsLayout {
        observed,
        intervals,
        speed: u8::try_from(crate::inventory::speed(device)?.kernel_value())?,
    })
}

fn collect(
    device: &Directory,
    bus_id: &str,
    include_intervals: bool,
) -> Result<(LayoutObservation, Vec<(u8, u8)>)> {
    let mut intervals = Vec::new();
    let configuration = device.text("bConfigurationValue")?;
    let mut layout = LayoutObservation {
        configuration: if configuration.is_empty() {
            0
        } else {
            configuration.parse()?
        },
        alternates: vec![],
        endpoints: vec![],
    };
    for name in device.entries(1024)? {
        if !name.starts_with(&format!("{bus_id}:")) {
            continue;
        }
        let interface = device.child(&name)?;
        let number = u8::try_from(interface.number("bInterfaceNumber", 16)?)?;
        let alternate = u8::try_from(interface.number("bAlternateSetting", 10)?)?;
        ensure!(
            !layout.alternates.iter().any(|(n, _)| *n == number),
            "duplicate cached USB interface"
        );
        layout.alternates.push((number, alternate));
        for endpoint in interface.entries(128)? {
            if !endpoint.starts_with("ep_") {
                continue;
            }
            let endpoint = interface.child(&endpoint)?;
            let mut address = u8::try_from(endpoint.number("bEndpointAddress", 16)?)?;
            let attributes = u8::try_from(endpoint.number("bmAttributes", 16)?)?;
            let transfer_type = match attributes & 3 {
                0 => {
                    address &= 0x0f;
                    TransferType::Control
                }
                1 => TransferType::Isochronous,
                2 => TransferType::Bulk,
                _ => TransferType::Interrupt,
            };
            ensure!(
                address & 0x0f != 0 && address & 0x70 == 0,
                "invalid cached USB endpoint"
            );
            if include_intervals {
                intervals.push((address, u8::try_from(endpoint.number("bInterval", 16)?)?));
            }
            layout.endpoints.push(EndpointObservation {
                interface: number,
                address,
                transfer_type,
            });
            ensure!(
                layout.endpoints.len() <= 30,
                "cached USB endpoint count exceeds limit"
            );
        }
        ensure!(
            layout.alternates.len() <= 255,
            "cached USB interface count exceeds limit"
        );
    }
    layout.alternates.sort_unstable();
    layout
        .endpoints
        .sort_by_key(|endpoint| (endpoint.address, endpoint.interface));
    intervals.sort_unstable();
    Ok((layout, intervals))
}
