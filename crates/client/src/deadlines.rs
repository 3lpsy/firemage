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
mod tests {
    use super::super::Client;
    use std::time::Duration;

    #[test]
    fn mounted_operations_allow_server_budgets_while_ordinary_requests_stay_bounded() {
        let client = Client::new("http://127.0.0.1:1", None, None).unwrap();
        for (method, path, long) in [
            ("GET", "/v1/vms", false),
            ("GET", "/v1/mounts/id/source", false),
            ("POST", "/v1/vms/id/actions", true),
            ("POST", "/v1/vms/id/snapshots/restore", true),
            ("GET", "/v1/mounts/id/status", true),
            ("PUT", "/v1/vms/id/mounts", true),
        ] {
            let request = client
                .authenticated_request(method, path)
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(
                request.timeout().copied(),
                (!long).then_some(Duration::from_secs(900))
            );
        }
    }
}
