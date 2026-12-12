pub(super) fn is_mount_operation(method: &str, path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    matches!(parts.as_slice(), ["v1", "mounts", _, ..]) && !path.ends_with("/source")
        || method == "POST"
            && matches!(
                parts.as_slice(),
                ["v1", "vms", _, "actions" | "snapshots"]
                    | ["v1", "vms", _, "snapshots", "restore"]
            )
        || method == "PUT" && matches!(parts.as_slice(), ["v1", "vms", _, "mounts"])
}

#[cfg(test)]
mod tests;
