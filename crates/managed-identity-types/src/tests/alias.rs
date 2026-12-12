use crate::ensure_identity_alias;

#[test]
fn aliases_cannot_be_confused_with_resource_ids() {
    for alias in [
        "3706b1f3-26a5-4f7d-a8de-61e34e84a688",
        "3706b1f326a54f7da8de61e34e84a688",
        "00000000-0000-0000-0000-000000000000",
    ] {
        assert!(
            ensure_identity_alias(alias)
                .unwrap_err()
                .to_string()
                .contains("resource ID")
        );
    }
    for alias in [
        "forge-ssh",
        "tls-client-1",
        "3706b1f3",
        "agent-3706b1f326a54f7da8de61e34e84a688",
    ] {
        ensure_identity_alias(alias).unwrap();
    }
}
