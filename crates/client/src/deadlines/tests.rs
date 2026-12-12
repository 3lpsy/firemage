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
