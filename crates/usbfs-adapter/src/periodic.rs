use crate::observation::UsbfsLayout;
use anyhow::{Result, ensure};
use firemage_usbip_protocol::{DescriptorLayout, TransferType};

// Kernel descriptor fixups can change bInterval; never schedule chunks from an unconfirmed raw value.
pub(crate) fn intervals(layout: &DescriptorLayout, cached: &UsbfsLayout) -> Result<Vec<(u8, u32)>> {
    ensure!(
        cached.intervals.len() <= 30 && cached.intervals.len() == cached.observed.endpoints.len(),
        "USBFS cached intervals incomplete"
    );
    ensure!(
        matches!(cached.speed, 1 | 2 | 3 | 5 | 6),
        "unsupported cached USB speed"
    );
    let mut intervals = cached.intervals.clone();
    intervals.sort_unstable();
    ensure!(
        intervals
            .windows(2)
            .all(|values| values[0].0 != values[1].0),
        "duplicate cached USBFS endpoint interval"
    );
    let mut effective_intervals = Vec::with_capacity(intervals.len());
    for endpoint in &cached.observed.endpoints {
        let interval = intervals
            .iter()
            .find(|(address, _)| *address == endpoint.address)
            .ok_or_else(|| anyhow::anyhow!("cached USBFS interval missing"))?
            .1;
        if endpoint.transfer_type == TransferType::Isochronous {
            let actual = layout
                .interfaces()
                .filter(|interface| {
                    interface.configuration == cached.observed.configuration
                        && cached
                            .observed
                            .alternates
                            .contains(&(interface.number, interface.alternate))
                })
                .flat_map(|interface| &interface.endpoints)
                .find(|item| item.address == endpoint.address)
                .ok_or_else(|| anyhow::anyhow!("USBFS periodic descriptor missing"))?;
            ensure!(
                actual.interval == interval,
                "host cached ISO interval differs from descriptor; reconnect required"
            );
        }
        effective_intervals.push((
            endpoint.address,
            effective(interval, cached.speed, endpoint.transfer_type),
        ));
    }
    Ok(effective_intervals)
}

fn effective(interval: u8, speed: u8, kind: TransferType) -> u32 {
    if interval == 0 || !matches!(kind, TransferType::Interrupt | TransferType::Isochronous) {
        return 0;
    }
    if kind == TransferType::Interrupt && matches!(speed, 1 | 2) {
        return (1 << interval.ilog2()).min(128);
    }
    let maximum = match speed {
        1 | 2 => 1024,
        3 => 8192,
        _ => 32768,
    };
    (1u32 << (interval - 1).min(15)).min(maximum)
}

#[cfg(test)]
mod tests;
