use firemage_cli_support::backend::Backend;
use firemage_cli_support::print;
use firemage_wire::{HardwareEnroll, HardwareIdentity, HardwareLifetime, HardwareObservation};

pub async fn device(backend: &Backend, value: &str) -> anyhow::Result<String> {
    if uuid::Uuid::parse_str(value).is_ok() {
        return Ok(value.into());
    }
    let matches: Vec<_> = backend
        .hardware_inventory()
        .await?
        .devices
        .into_iter()
        .filter(|device| device.alias == value)
        .collect();
    anyhow::ensure!(
        matches.len() == 1,
        "hardware device not found or alias is ambiguous"
    );
    Ok(matches[0].id.to_string())
}

pub async fn enroll(
    backend: &Backend,
    value: &str,
    alias: String,
    revision: Option<u64>,
) -> anyhow::Result<()> {
    firemage_wire::ensure_hardware_alias(&alias)?;
    let inventory = backend.hardware_inventory().await?;
    let direct = backend.direct().is_some();
    let matches: Vec<_> = inventory
        .observations
        .into_iter()
        .filter(|row| is_observation(row, value, direct))
        .collect();
    anyhow::ensure!(
        matches.len() == 1,
        "current hardware observation not found or selector is ambiguous; refresh hardware list"
    );
    let observed = &matches[0];
    anyhow::ensure!(
        !direct || observed.lifetime == HardwareLifetime::Durable,
        "temporary hardware access cannot survive separate direct commands; use server mode"
    );
    anyhow::ensure!(
        revision.is_none_or(|revision| revision == observed.revision),
        "hardware observation changed; refresh hardware list"
    );
    print(
        &backend
            .enroll_hardware(HardwareEnroll {
                observation: observed.id,
                revision: observed.revision,
                alias,
            })
            .await?,
    )
}

pub(super) fn is_observation(row: &HardwareObservation, value: &str, direct: bool) -> bool {
    if row.id.to_string() == value {
        return true;
    }
    if !direct || row.lifetime != HardwareLifetime::Durable {
        return false;
    }
    match &row.identity {
        HardwareIdentity::RawUsb {
            vendor,
            product,
            serial: Some(serial),
            observation: None,
            ..
        } => {
            let fields: Vec<_> = value.splitn(4, ':').collect();
            fields.len() == 4
                && fields[0] == "usb"
                && u16::from_str_radix(fields[1], 16).ok() == Some(*vendor)
                && u16::from_str_radix(fields[2], 16).ok() == Some(*product)
                && fields[3] == serial
        }
        HardwareIdentity::RawUsb { .. } => false,
        HardwareIdentity::Usbmuxd { udid } => udid == value,
        HardwareIdentity::Bluetooth {
            adapter, address, ..
        } => format!("{adapter}/{address}") == value,
    }
}
