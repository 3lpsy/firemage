use serde_json::Value;

pub(super) fn is_growable(spec: &Value) -> bool {
    spec["kind"] != "job" && spec["socket"].is_null() && spec["rootfs"]["kind"] == "oci"
}

pub(super) fn with_size(spec: &Value, input: &str) -> Result<Value, String> {
    if !is_growable(spec) {
        return Err("Only managed OCI root disks on Persistent VMs can grow here.".into());
    }
    let current = spec["rootfs"]["size_mib"]
        .as_u64()
        .ok_or("The configured root disk size is unavailable.")?;
    let size = input
        .parse::<u64>()
        .map_err(|_| "Enter a whole number of MiB.")?;
    if !(16..=firemage_wire::MAX_OCI_DISK_MIB).contains(&size) {
        return Err("Root disk size must be 16-65536 MiB.".into());
    }
    if size <= current {
        return Err(format!(
            "Enter a size greater than {current} MiB. Root disks cannot shrink."
        ));
    }
    let mut updated = spec.clone();
    updated["rootfs"]["size_mib"] = size.into();
    Ok(updated)
}
